//! Token-aware hygiene for macro quote fragments.
//!
//! Quote interpolation is wrapped by the evaluator with private-use markers so
//! this pass can distinguish quote-authored syntax from caller syntax.  We
//! parse the combined fragment, then rename only tokens that came entirely
//! from the quote itself.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{ModuleId, SemanticModel};
use tsp_syntax::ast::{
    BindingPattern, ClassMember, Declaration, EnumBody, ExportKind, ExportModifier, ExprKind,
    Ident, InterfaceMember, ModuleItem, Pattern, PatternKind, Statement, StmtKind,
};
use tsp_syntax::{lex, parse, Keyword, TokenKind};

use super::ast_bridge::RenderedText;

pub(crate) const RAW_START: char = '\u{E000}';
pub(crate) const RAW_END: char = '\u{E001}';
pub(crate) const SPLICE_START: char = '\u{E002}';
pub(crate) const SPLICE_END: char = '\u{E003}';

struct Part {
    start: usize,
    end: usize,
    raw: bool,
}

#[derive(Clone)]
struct Binding {
    rename: Option<String>,
}

pub(crate) struct Hygienized {
    pub rendered: RenderedText,
    pub free_refs: Vec<FreeReference>,
}

pub(crate) struct FreeReference {
    pub name: String,
    pub alias: String,
    pub type_only: bool,
    pub already_exported: bool,
}

/// Renames quote-introduced locals and quote-origin free module references.
pub(crate) fn hygienize(
    model: &SemanticModel,
    def_module: ModuleId,
    target_module: ModuleId,
    site_id: u32,
    module_level: bool,
    member_container: Option<&str>,
    rendered: &RenderedText,
) -> Hygienized {
    let parts = split_parts(&rendered.text);
    let prefix = member_container.map_or_else(String::new, |kind| format!("{kind} __Quote {{\n"));
    let suffix = if member_container.is_some() {
        "\n}"
    } else {
        ""
    };
    let mut analysis = prefix.clone();
    let mut raw_ranges = Vec::new();
    let mut origins = Vec::new();
    for part in &parts {
        let start = analysis.len() as u32;
        analysis.push_str(&rendered.text[part.start..part.end]);
        if part.raw {
            raw_ranges.push((start, analysis.len() as u32));
            if let Ok(index) = rendered
                .origins
                .binary_search_by_key(&(part.start as u32), |origin| origin.offset)
            {
                let origin = rendered.origins[index];
                if origin.span.len() as usize == part.end - part.start {
                    origins.push(crate::eval::value::RenderedOrigin {
                        offset: start,
                        ..origin
                    });
                }
            }
        }
    }
    analysis.push_str(suffix);

    let tokens: Vec<_> = lex(SourceId(0), &analysis).tokens;
    let mut edits: HashMap<(u32, u32), String> = HashMap::new();
    let syntax = parse(SourceId(0), &analysis);
    let mut literal_names = HashSet::new();
    let mut named_exports = HashSet::new();
    for item in &syntax.file.items {
        let ModuleItem::Export(export) = item else {
            continue;
        };
        if let ExportKind::Named(specifiers, source) = &export.kind {
            for specifier in specifiers {
                if let Some(alias) = &specifier.alias {
                    literal_names.insert(span_key(alias.span));
                } else if source.is_none() {
                    named_exports.insert(specifier.name.name.as_str());
                }
                if source.is_some() {
                    literal_names.insert(span_key(specifier.name.span));
                }
            }
        }
    }
    let mut free_refs = Vec::new();
    let mut free_aliases: HashMap<String, String> = HashMap::new();
    let module_scope = model.analysis().module_scopes.get(&def_module).copied();
    let tokens_len = tokens.len();
    let mut i = 0usize;
    let mut scopes: Vec<HashMap<String, Binding>> = vec![HashMap::new()];
    // All sibling nodes in an invocation have already been joined. Prebind
    // their module declarations before visiting references, including forward
    // references in other returned nodes.
    for item in &syntax.file.items {
        if let ModuleItem::Statement(statement) = item {
            collect_member_names(statement, &mut literal_names);
            if module_level {
                for (name, exported) in module_bindings(statement) {
                    let binding = if is_raw(name.span, &raw_ranges) {
                        register_binding(
                            name,
                            site_id,
                            exported || named_exports.contains(name.name.as_str()),
                            &mut edits,
                        )
                    } else {
                        Binding { rename: None }
                    };
                    scopes[0].insert(name.name.clone(), binding);
                }
            }
        }
    }
    let mut pending: Vec<(String, Binding)> = Vec::new();
    let MatchBindings {
        scopes: mut match_scopes,
        arrows: match_arrows,
        pattern_tokens,
    } = match_bindings(&tokens, &analysis, &raw_ranges, site_id, &mut edits);
    let mut arrow_bindings = HashMap::new();
    let mut scope_ends = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Arrow || index == 0 || match_arrows.contains(&index) {
            continue;
        }
        let range = if is_ident(tokens[index - 1].kind) {
            Some(index - 1..index)
        } else if tokens[index - 1].kind == TokenKind::RightParen {
            matching_open(
                &tokens,
                index - 1,
                TokenKind::LeftParen,
                TokenKind::RightParen,
            )
            .map(|open| open + 1..index - 1)
        } else {
            None
        };
        if let Some(range) = range {
            let mut bindings = Vec::new();
            for binding in binding_list(&tokens[range]) {
                if let Some(binding) =
                    rename_binding(binding, &analysis, &raw_ranges, site_id, &mut edits)
                {
                    bindings.push(binding);
                }
            }
            arrow_bindings.insert(index, bindings);
        }
    }

    while i < tokens_len {
        let token = tokens[i];
        let kind = token.kind;
        let in_raw = is_raw(token.span, &raw_ranges);
        while scope_ends.last() == Some(&i) {
            scope_ends.pop();
            scopes.pop();
        }
        if let Some((end, bindings)) = match_scopes.remove(&i) {
            scopes.push(bindings);
            scope_ends.push(end);
        }
        if kind == TokenKind::Keyword(Keyword::For) {
            let open = i
                + 1
                + usize::from(
                    tokens
                        .get(i + 1)
                        .is_some_and(|t| t.kind == TokenKind::Keyword(Keyword::Await)),
                );
            if let Some(close) =
                matching_close(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
            {
                let end = matching_close(
                    &tokens,
                    close + 1,
                    TokenKind::LeftBrace,
                    TokenKind::RightBrace,
                )
                .map_or_else(|| expression_end(&tokens, close + 1), |end| end + 1);
                scopes.push(HashMap::new());
                scope_ends.push(end);
            }
        }
        if let Some(bindings) = arrow_bindings.remove(&i) {
            if tokens
                .get(i + 1)
                .is_some_and(|t| t.kind == TokenKind::LeftBrace)
            {
                pending.extend(bindings);
            } else {
                scopes.push(bindings.into_iter().collect());
                scope_ends.push(expression_end(&tokens, i + 1));
            }
        }
        if kind == TokenKind::LeftBrace {
            let bindings = std::mem::take(&mut pending);
            let mut scope = HashMap::new();
            for (name, binding) in bindings {
                scope.insert(name, binding);
            }
            scopes.push(scope);
            i += 1;
            continue;
        }
        if kind == TokenKind::RightBrace {
            if scopes.len() > 1 {
                scopes.pop();
            }
            i += 1;
            continue;
        }
        if !in_raw {
            i += 1;
            continue;
        }
        let text = &analysis[token.span.start as usize..token.span.end as usize];
        if let TokenKind::Keyword(keyword) = kind {
            if matches!(keyword, Keyword::Const | Keyword::Let | Keyword::Using)
                && !pattern_tokens.contains(&i)
            {
                let end = fragment_end(&tokens, i + 1, false);
                for token in binding_list(&tokens[i + 1..end]) {
                    if let Some((name, binding)) =
                        rename_binding(token, &analysis, &raw_ranges, site_id, &mut edits)
                    {
                        scopes.last_mut().unwrap().insert(name, binding);
                    }
                }
                i += 1;
                continue;
            }
            if keyword == Keyword::Function {
                let mut name_index = i + 1;
                if name_index < tokens_len && tokens[name_index].kind == TokenKind::Star {
                    name_index += 1;
                }
                if let Some(token) = tokens.get(name_index).filter(|token| is_ident(token.kind)) {
                    if let Some((name, binding)) =
                        rename_binding(token, &analysis, &raw_ranges, site_id, &mut edits)
                    {
                        scopes.last_mut().unwrap().insert(name, binding);
                    }
                }
                if let Some(open) =
                    (name_index..tokens_len).find(|idx| tokens[*idx].kind == TokenKind::LeftParen)
                {
                    if let Some(close) =
                        matching_close(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
                    {
                        for token in binding_list(&tokens[open + 1..close]) {
                            pending.extend(rename_binding(
                                token,
                                &analysis,
                                &raw_ranges,
                                site_id,
                                &mut edits,
                            ));
                        }
                    }
                }
            }
            if keyword == Keyword::Catch {
                let open = i + 1;
                if let Some(close) =
                    matching_close(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
                {
                    for token in binding_pattern(&tokens[open + 1..close], &mut 0) {
                        pending.extend(rename_binding(
                            token,
                            &analysis,
                            &raw_ranges,
                            site_id,
                            &mut edits,
                        ));
                    }
                }
            }
            i += 1;
            continue;
        }
        if kind != TokenKind::Ident {
            i += 1;
            continue;
        }
        // Property access is never a lexical identifier reference.
        if i > 0 && matches!(tokens[i - 1].kind, TokenKind::Dot | TokenKind::QuestionDot) {
            i += 1;
            continue;
        }
        if edits.contains_key(&(token.span.start, token.span.end)) {
            i += 1;
            continue;
        }
        // Tuple element labels are not references (including in match
        // patterns' type annotations).
        if tokens
            .get(i + 1)
            .is_some_and(|t| t.kind == TokenKind::Colon)
            && i > 0
            && matches!(
                tokens[i - 1].kind,
                TokenKind::LeftBracket | TokenKind::Comma
            )
        {
            i += 1;
            continue;
        }
        if literal_names.contains(&span_key(token.span)) {
            i += 1;
            continue;
        }
        if let Some(binding) = scopes.iter().rev().find_map(|scope| scope.get(text)) {
            if let Some(rename) = &binding.rename {
                edits.insert((token.span.start, token.span.end), rename.clone());
            }
            i += 1;
            continue;
        }
        // Free references resolve in the macro definition module.
        if let Some(scope) = module_scope {
            let alias = if let Some(alias) = free_aliases.get(text) {
                Some(alias.clone())
            } else {
                free_reference(model, def_module, scope, text).map(
                    |(type_only, already_exported)| {
                        let alias = format!(
                            "__tsp_hyg_ref_{}_{site_id}_{}",
                            target_module.0,
                            free_refs.len()
                        );
                        free_refs.push(FreeReference {
                            name: text.to_string(),
                            alias: alias.clone(),
                            type_only,
                            already_exported,
                        });
                        free_aliases.insert(text.to_string(), alias.clone());
                        alias
                    },
                )
            };
            if let Some(alias) = alias {
                edits.insert((token.span.start, token.span.end), alias);
            }
        }
        i += 1;
    }

    let mut edited = RenderedText::default();
    let mut cursor = prefix.len() as u32;
    let end_of_payload = (analysis.len() - suffix.len()) as u32;
    let mut sorted: Vec<_> = edits.into_iter().collect();
    sorted.sort_by_key(|((start, _), _)| *start);
    // Wrappers are used for parsing member fragments only. Rewritten
    // identifiers have no exact origin, even if the byte lengths happen to
    // match; copy provenance only for the untouched pieces.
    for ((start, end), replacement) in sorted.into_iter().chain(std::iter::once((
        (end_of_payload, end_of_payload),
        String::new(),
    ))) {
        if start < cursor || end > end_of_payload {
            continue;
        }
        let dest = edited.text.len() as u32;
        edited.origins.extend(
            origins
                [origins.partition_point(|origin| origin.offset + origin.span.len() <= cursor)..]
                .iter()
                .take_while(|origin| origin.offset < start)
                .filter_map(|origin| origin.copy(cursor, start, dest)),
        );
        edited
            .text
            .push_str(&analysis[cursor as usize..start as usize]);
        edited.text.push_str(&replacement);
        cursor = end;
    }

    Hygienized {
        rendered: edited,
        free_refs,
    }
}

fn split_parts(input: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        let ch = input[index..].chars().next().unwrap();
        if matches!(ch, RAW_START | SPLICE_START) {
            let raw = ch == RAW_START;
            let close = if raw { RAW_END } else { SPLICE_END };
            let start = index + ch.len_utf8();
            let end = input[start..]
                .find(close)
                .map_or(input.len(), |offset| start + offset);
            out.push(Part { start, end, raw });
            index = end + close.len_utf8();
        } else {
            let start = index;
            index += ch.len_utf8();
            while index < input.len() {
                let next = input[index..].chars().next().unwrap();
                if next == RAW_START || next == SPLICE_START {
                    break;
                }
                index += next.len_utf8();
            }
            out.push(Part {
                start,
                end: index,
                raw: false,
            });
        }
    }
    out
}

fn is_ident(kind: TokenKind) -> bool {
    kind == TokenKind::Ident
}

fn span_key(span: Span) -> (u32, u32) {
    (span.start, span.end)
}

fn is_raw(span: Span, ranges: &[(u32, u32)]) -> bool {
    ranges
        .iter()
        .any(|(start, end)| span.start >= *start && span.end <= *end)
}

fn binding_names<'a>(pattern: &'a BindingPattern, names: &mut Vec<&'a Ident>) {
    match pattern {
        BindingPattern::Ident { name, .. } => names.push(name),
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten().chain(rest.as_deref()) {
                binding_names(element, names);
            }
        }
    }
}

fn module_bindings(statement: &Statement) -> Vec<(&Ident, bool)> {
    let named = match &statement.kind {
        StmtKind::Variable(variable) => {
            let mut names = Vec::new();
            binding_names(&variable.pattern, &mut names);
            return names
                .into_iter()
                .map(|name| (name, variable.is_export))
                .collect();
        }
        StmtKind::TypeAlias(alias) => Some((&alias.name, alias.is_export)),
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::Function(decl) => decl
                .name
                .as_ref()
                .map(|name| (name, decl.export != ExportModifier::None)),
            Declaration::Class(decl) => decl
                .name
                .as_ref()
                .map(|name| (name, decl.export != ExportModifier::None)),
            Declaration::Interface(decl) => Some((&decl.name, decl.is_export)),
            Declaration::Enum(decl) => Some((&decl.name, decl.is_export)),
            Declaration::TypeBlock(decl) => Some((&decl.name, decl.is_export)),
            _ => None,
        },
        _ => None,
    };
    named.into_iter().collect()
}

fn collect_member_names(statement: &Statement, names: &mut HashSet<(u32, u32)>) {
    let mut add = |name: &Ident| {
        names.insert(span_key(name.span));
    };
    if let StmtKind::Decl(declaration) = &statement.kind {
        match declaration.as_ref() {
            Declaration::Class(decl) => {
                for member in &decl.members {
                    match member {
                        ClassMember::Field { name, .. }
                        | ClassMember::Method { name, .. }
                        | ClassMember::Getter { name, .. }
                        | ClassMember::Setter { name, .. } => add(name),
                        _ => {}
                    }
                }
            }
            Declaration::Interface(decl) => {
                for member in &decl.members {
                    match member {
                        InterfaceMember::Field { name, .. }
                        | InterfaceMember::Method { name, .. }
                        | InterfaceMember::Getter { name, .. }
                        | InterfaceMember::Setter { name, .. } => add(name),
                        _ => {}
                    }
                }
            }
            Declaration::Enum(decl) => match &decl.body {
                EnumBody::Constant(members) => members.iter().for_each(|member| add(&member.name)),
                EnumBody::Tagged(members) => members.iter().for_each(|member| add(&member.name)),
            },
            Declaration::Namespace(decl) => {
                for item in &decl.items {
                    if let tsp_syntax::ast::NamespaceItem::Statement(statement) = item {
                        collect_member_names(statement, names);
                    }
                }
            }
            _ => {}
        }
    }
}

fn register_binding(
    name: &Ident,
    site_id: u32,
    preserve: bool,
    edits: &mut HashMap<(u32, u32), String>,
) -> Binding {
    let rename = (!preserve).then(|| format!("__tsp_hyg_{site_id}_{}", name.name));
    edits.insert(
        span_key(name.span),
        rename.clone().unwrap_or_else(|| name.name.clone()),
    );
    Binding { rename }
}

fn pattern_names<'a>(pattern: &'a Pattern, names: &mut Vec<&'a Ident>) {
    match &pattern.kind {
        PatternKind::Ident { name, .. } | PatternKind::Type { name, .. } => names.push(name),
        PatternKind::Or(patterns)
        | PatternKind::Enum {
            args: Some(patterns),
            ..
        } => {
            for pattern in patterns {
                pattern_names(pattern, names);
            }
        }
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten().chain(rest.as_deref()) {
                pattern_names(element, names);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct MatchBindings {
    scopes: HashMap<usize, (usize, HashMap<String, Binding>)>,
    arrows: HashSet<usize>,
    pattern_tokens: HashSet<usize>,
}

/// Parse just the balanced `match (...) { ... }` fragment. This also handles
/// matches inside a quoted statement or member fragment, without treating
/// arbitrary colons in arm bodies or type annotations as pattern bindings.
fn match_bindings(
    tokens: &[tsp_syntax::Token],
    analysis: &str,
    raw_ranges: &[(u32, u32)],
    site_id: u32,
    edits: &mut HashMap<(u32, u32), String>,
) -> MatchBindings {
    let mut result = MatchBindings::default();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Keyword(Keyword::Match) {
            continue;
        }
        let Some(close) = matching_close(
            tokens,
            index + 1,
            TokenKind::LeftParen,
            TokenKind::RightParen,
        ) else {
            continue;
        };
        let Some(end) = matching_close(
            tokens,
            close + 1,
            TokenKind::LeftBrace,
            TokenKind::RightBrace,
        ) else {
            continue;
        };
        let start = token.span.start;
        let parsed = parse(
            SourceId(0),
            &analysis[start as usize..tokens[end].span.end as usize],
        );
        let Some(ModuleItem::Statement(Statement {
            kind: StmtKind::Expr { expr, .. },
            ..
        })) = parsed.file.items.first()
        else {
            continue;
        };
        let ExprKind::Match(matched) = &expr.kind else {
            continue;
        };
        let at = |offset| tokens.partition_point(|token| token.span.start < start + offset);
        for arm in &matched.arms {
            let after_pattern = at(arm.pattern.span.end);
            let end = at(arm.span.end);
            let arrow = arm
                .guard
                .as_ref()
                .map_or(after_pattern, |guard| at(guard.span.end) + 1);
            if arrow >= end || tokens[arrow].kind != TokenKind::Arrow {
                continue;
            }
            result.arrows.insert(arrow);
            result
                .pattern_tokens
                .extend(at(arm.pattern.span.start)..after_pattern);
            let mut bindings = Vec::new();
            pattern_names(&arm.pattern, &mut bindings);
            let bindings: HashMap<_, _> = bindings
                .into_iter()
                .filter_map(|name| {
                    let mut name = name.clone();
                    name.span.start += start;
                    name.span.end += start;
                    is_raw(name.span, raw_ranges).then(|| {
                        let binding = register_binding(&name, site_id, false, edits);
                        (name.name, binding)
                    })
                })
                .collect();
            if !bindings.is_empty() {
                result.scopes.insert(after_pattern, (end, bindings));
            }
        }
    }
    result
}

fn token_text<'a>(token: &tsp_syntax::Token, text: &'a str) -> &'a str {
    &text[token.span.start as usize..token.span.end as usize]
}

fn matching_open(
    tokens: &[tsp_syntax::Token],
    close: usize,
    open_kind: TokenKind,
    close_kind: TokenKind,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = close;
    loop {
        if tokens[index].kind == close_kind {
            depth += 1;
        } else if tokens[index].kind == open_kind {
            let next = depth.checked_sub(1)?;
            depth = next;
            if depth == 0 {
                return Some(index);
            }
        }
        if index == 0 {
            return None;
        }
        index -= 1;
    }
}

/// Use existing exports directly (including local aliases and re-exports).
/// Definition-scope names that aren't exported need a synthetic export.
fn free_reference(
    model: &SemanticModel,
    module: ModuleId,
    scope: tsp_sema::ScopeId,
    name: &str,
) -> Option<(bool, bool)> {
    let symbols = model.symbols();
    let value = symbols.lookup_value_in_scope(scope, name);
    let ty = symbols.lookup_type_in_scope(scope, name);
    if value.is_some() || ty.is_some() {
        return Some((value.is_none(), false));
    }
    let exported = symbols.module_exports(module)?.named.get(name)?;
    Some((exported.value.is_none(), true))
}

fn matching_close(
    tokens: &[tsp_syntax::Token],
    open: usize,
    left: TokenKind,
    right: TokenKind,
) -> Option<usize> {
    if tokens.get(open)?.kind != left {
        return None;
    }
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        if token.kind == left {
            depth += 1;
        } else if token.kind == right {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn opening_delimiter(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::LeftParen | TokenKind::LeftBracket | TokenKind::LeftBrace
    )
}

fn closing_delimiter(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace
    )
}

fn fragment_end(tokens: &[tsp_syntax::Token], start: usize, stop_at_comma: bool) -> usize {
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        if depth == 0
            && (closing_delimiter(token.kind)
                || matches!(token.kind, TokenKind::Semicolon | TokenKind::Eof)
                || stop_at_comma && token.kind == TokenKind::Comma
                || index > start
                    && token.preceded_by_newline
                    && matches!(
                        token.kind,
                        TokenKind::Keyword(
                            Keyword::Const
                                | Keyword::Let
                                | Keyword::Using
                                | Keyword::Return
                                | Keyword::If
                                | Keyword::For
                                | Keyword::While
                                | Keyword::Function
                        )
                    ))
        {
            return index;
        }
        if opening_delimiter(token.kind) {
            depth += 1;
        } else if closing_delimiter(token.kind) {
            depth -= 1;
        }
    }
    tokens.len()
}

fn expression_end(tokens: &[tsp_syntax::Token], start: usize) -> usize {
    fragment_end(tokens, start, true)
}

/// Only inspect binder positions, never default expressions or annotations.
fn binding_list(tokens: &[tsp_syntax::Token]) -> Vec<&tsp_syntax::Token> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        out.extend(binding_pattern(tokens, &mut index));
        let mut depth = 0;
        let mut angles = 0;
        let mut in_type = false;
        while let Some(token) = tokens.get(index) {
            index += 1;
            if opening_delimiter(token.kind) {
                depth += 1;
            } else if closing_delimiter(token.kind) {
                depth -= 1;
            } else if depth == 0 {
                match token.kind {
                    TokenKind::Colon => in_type = true,
                    TokenKind::Less if in_type => angles += 1,
                    TokenKind::Greater if in_type => angles = (angles - 1_i32).max(0),
                    TokenKind::Assign => {
                        in_type = false;
                        angles = 0;
                    }
                    TokenKind::Comma if angles == 0 => break,
                    _ => {}
                }
            }
        }
    }
    out
}

fn binding_pattern<'a>(
    tokens: &'a [tsp_syntax::Token],
    index: &mut usize,
) -> Vec<&'a tsp_syntax::Token> {
    let mut out = Vec::new();
    if tokens
        .get(*index)
        .is_some_and(|t| t.kind == TokenKind::Ellipsis)
    {
        *index += 1;
    }
    let Some(token) = tokens.get(*index) else {
        return out;
    };
    *index += 1;
    match token.kind {
        TokenKind::Ident => out.push(token),
        TokenKind::LeftBracket => {
            while let Some(token) = tokens.get(*index) {
                match token.kind {
                    TokenKind::RightBracket => {
                        *index += 1;
                        break;
                    }
                    TokenKind::Comma => *index += 1,
                    TokenKind::LeftBracket | TokenKind::Ident | TokenKind::Ellipsis => {
                        out.extend(binding_pattern(tokens, index));
                    }
                    _ => break,
                }
            }
        }
        _ => {}
    }
    out
}

fn rename_binding(
    token: &tsp_syntax::Token,
    text: &str,
    raw_ranges: &[(u32, u32)],
    site_id: u32,
    edits: &mut HashMap<(u32, u32), String>,
) -> Option<(String, Binding)> {
    let name = token_text(token, text);
    if !is_raw(token.span, raw_ranges) || edits.contains_key(&span_key(token.span)) {
        return None;
    }
    let rename = format!("__tsp_hyg_{site_id}_{name}");
    edits.insert((token.span.start, token.span.end), rename.clone());
    Some((
        name.to_owned(),
        Binding {
            rename: Some(rename),
        },
    ))
}

/// Computes a relative module specifier without relying on the process cwd.
pub(crate) fn relative_specifier(from: &str, to: &str) -> String {
    let from = Path::new(from).parent().unwrap_or_else(|| Path::new(""));
    let to = Path::new(to);
    let from_parts: Vec<_> = from
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect();
    let to_parts: Vec<_> = to
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect();
    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> =
        std::iter::repeat_n("..".to_string(), from_parts.len() - common).collect();
    for component in &to_parts[common..] {
        parts.push(component.as_os_str().to_string_lossy().to_string());
    }
    let mut result = parts.join("/");
    if let Some(stripped) = result.strip_suffix(".tsp") {
        result = stripped.to_string();
    }
    if !result.starts_with('.') {
        result = format!("./{result}");
    }
    result
}
