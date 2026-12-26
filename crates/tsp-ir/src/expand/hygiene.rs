//! Token-aware hygiene for macro quote fragments.
//!
//! Quote interpolation is wrapped by the evaluator with private-use markers so
//! this pass can distinguish quote-authored syntax from caller syntax.  We
//! replace splices with parseable placeholder identifiers, lex the combined
//! fragment, then rename only tokens that came from the quote itself.

use std::collections::HashMap;
use std::path::{Component, Path};

use tsp_diagnostics::SourceId;
use tsp_sema::{ModuleId, SemanticModel};
use tsp_syntax::ast::{ExportKind, ModuleItem};
use tsp_syntax::{lex, Keyword, TokenKind};

pub(crate) const RAW_START: char = '\u{E000}';
pub(crate) const RAW_END: char = '\u{E001}';
pub(crate) const SPLICE_START: char = '\u{E002}';
pub(crate) const SPLICE_END: char = '\u{E003}';

enum Part {
    Raw(String),
    Splice(String),
}

#[derive(Clone)]
struct Binding {
    rename: Option<String>,
}

pub(crate) struct Hygienized {
    pub text: String,
    pub free_refs: Vec<FreeReference>,
}

pub(crate) struct FreeReference {
    pub name: String,
    pub alias: String,
    pub type_only: bool,
    pub source: Option<String>,
}

/// Renames quote-introduced locals and quote-origin free module references.
pub(crate) fn hygienize(
    model: &SemanticModel,
    def_module: ModuleId,
    target_module: ModuleId,
    site_id: u32,
    module_level: bool,
    rendered: &str,
) -> Hygienized {
    let parts = split_parts(rendered);
    let mut analysis = String::new();
    let mut placeholders = Vec::new();
    let mut raw_ranges = Vec::new();
    for part in &parts {
        match part {
            Part::Raw(text) => {
                let start = analysis.len() as u32;
                analysis.push_str(text);
                raw_ranges.push((start, analysis.len() as u32));
            }
            Part::Splice(text) => {
                let name = format!("__tsp_splice_{}__", placeholders.len());
                let start = analysis.len() as u32;
                analysis.push_str(&name);
                let end = analysis.len() as u32;
                placeholders.push((start, end, text.clone()));
                raw_ranges.push((start, start));
            }
        }
    }

    let tokens: Vec<_> = lex(SourceId(0), &analysis).tokens;
    let mut edits: HashMap<(u32, u32), String> = HashMap::new();
    let mut free_refs = Vec::new();
    let mut free_aliases: HashMap<String, String> = HashMap::new();
    let module_scope = model.analysis().module_scopes.get(&def_module).copied();
    let tokens_len = tokens.len();
    let mut i = 0usize;
    let mut scopes: Vec<HashMap<String, Binding>> = vec![HashMap::new()];
    let mut pending: Vec<(String, Binding)> = Vec::new();
    let mut brace_kinds: Vec<bool> = Vec::new();
    let mut match_depth = 0usize;
    let mut arrow_bindings = HashMap::new();
    let mut scope_ends = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Arrow || index == 0 {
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
                    rename_binding(binding, &analysis, site_id, false, &mut edits)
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
        let in_raw = raw_ranges
            .iter()
            .any(|(start, end)| token.span.start >= *start && token.span.end <= *end);
        while scope_ends.last() == Some(&i) {
            scope_ends.pop();
            scopes.pop();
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
            let is_class = i > 0
                && matches!(
                    tokens[i - 1].kind,
                    TokenKind::Keyword(
                        Keyword::Class | Keyword::Interface | Keyword::Enum | Keyword::Namespace
                    )
                );
            let bindings = std::mem::take(&mut pending);
            let mut scope = HashMap::new();
            for (name, binding) in bindings {
                scope.insert(name, binding);
            }
            scopes.push(scope);
            brace_kinds.push(is_class);
            i += 1;
            continue;
        }
        if kind == TokenKind::RightBrace {
            if scopes.len() > 1 {
                scopes.pop();
            }
            brace_kinds.pop();
            i += 1;
            continue;
        }
        if !in_raw {
            i += 1;
            continue;
        }
        let text = &analysis[token.span.start as usize..token.span.end as usize];
        if text.starts_with("__tsp_splice_") {
            i += 1;
            continue;
        }
        if matches!(kind, TokenKind::Keyword(Keyword::Match)) {
            match_depth += 1;
        }
        if let TokenKind::Keyword(keyword) = kind {
            if matches!(keyword, Keyword::Const | Keyword::Let | Keyword::Using) {
                let preserve = module_level && scopes.len() == 1;
                let end = fragment_end(&tokens, i + 1, false);
                for token in binding_list(&tokens[i + 1..end]) {
                    if let Some((name, binding)) =
                        rename_binding(token, &analysis, site_id, preserve, &mut edits)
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
                if name_index < tokens_len
                    && is_ident(tokens[name_index].kind)
                    && tokens[name_index].kind != TokenKind::Keyword(Keyword::Function)
                {
                    let name = token_text(&tokens[name_index], &analysis).to_string();
                    let preserve = module_level && scopes.len() == 1;
                    let binding = Binding {
                        rename: (!preserve).then(|| format!("__tsp_hyg_{site_id}_{name}")),
                    };
                    if let Some(rename) = &binding.rename {
                        edits.insert(
                            (tokens[name_index].span.start, tokens[name_index].span.end),
                            rename.clone(),
                        );
                    }
                    scopes.last_mut().unwrap().insert(name.clone(), binding);
                }
                if let Some(open) =
                    (name_index..tokens_len).find(|idx| tokens[*idx].kind == TokenKind::LeftParen)
                {
                    if let Some(close) =
                        matching_close(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
                    {
                        for token in binding_list(&tokens[open + 1..close]) {
                            pending.extend(rename_binding(
                                token, &analysis, site_id, false, &mut edits,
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
                        pending
                            .extend(rename_binding(token, &analysis, site_id, false, &mut edits));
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
        // Match-arm typed bindings: `(n: Int) => ...`.
        if match_depth > 0
            && tokens
                .get(i + 1)
                .is_some_and(|t| t.kind == TokenKind::Colon)
            && i > 0
            && matches!(
                tokens[i - 1].kind,
                TokenKind::LeftParen | TokenKind::Comma | TokenKind::Pipe
            )
            && scopes
                .last()
                .is_some_and(|scope| !scope.contains_key(text) && !is_member_body(&brace_kinds))
        {
            let binding = Binding {
                rename: Some(format!("__tsp_hyg_{site_id}_{text}")),
            };
            edits.insert(
                (token.span.start, token.span.end),
                binding.rename.clone().unwrap(),
            );
            pending.push((text.to_string(), binding));
            i += 1;
            continue;
        }
        if is_member_body(&brace_kinds)
            && (tokens.get(i + 1).is_some_and(|t| {
                matches!(
                    t.kind,
                    TokenKind::LeftParen | TokenKind::Colon | TokenKind::Question
                )
            }) || i > 0 && tokens[i - 1].kind == TokenKind::Comma)
        {
            i += 1;
            continue;
        }
        if scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(text))
            .is_some()
        {
            let binding = scopes
                .iter()
                .rev()
                .find_map(|scope| scope.get(text))
                .unwrap();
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
                free_reference(model, def_module, scope, text).map(|(name, type_only, source)| {
                    let alias = format!(
                        "__tsp_hyg_ref_{}_{site_id}_{}",
                        target_module.0,
                        free_refs.len()
                    );
                    free_refs.push(FreeReference {
                        name,
                        alias: alias.clone(),
                        type_only,
                        source,
                    });
                    free_aliases.insert(text.to_string(), alias.clone());
                    alias
                })
            };
            if let Some(alias) = alias {
                edits.insert((token.span.start, token.span.end), alias);
            }
        }
        i += 1;
    }

    let mut edited = String::with_capacity(analysis.len());
    let mut cursor = 0u32;
    let mut sorted: Vec<_> = edits.into_iter().collect();
    sorted.sort_by_key(|((start, _), _)| *start);
    for ((start, end), replacement) in sorted {
        if start < cursor {
            continue;
        }
        edited.push_str(&analysis[cursor as usize..start as usize]);
        edited.push_str(&replacement);
        cursor = end;
    }
    edited.push_str(&analysis[cursor as usize..]);

    let mut out = String::with_capacity(edited.len());
    let mut rest = edited.as_str();
    for (index, (_, _, original)) in placeholders.iter().enumerate() {
        let placeholder = format!("__tsp_splice_{index}__");
        if let Some(position) = rest.find(&placeholder) {
            out.push_str(&rest[..position]);
            out.push_str(original);
            rest = &rest[position + placeholder.len()..];
        }
    }
    out.push_str(rest);
    Hygienized {
        text: out,
        free_refs,
    }
}

fn split_parts(input: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut index = 0usize;
    let bytes = input.as_bytes();
    while index < input.len() {
        let ch = input[index..].chars().next().unwrap();
        if ch == RAW_START {
            index += ch.len_utf8();
            let start = index;
            while index < input.len() {
                let next = input[index..].chars().next().unwrap();
                if next == RAW_END {
                    break;
                }
                index += next.len_utf8();
            }
            out.push(Part::Raw(input[start..index].to_string()));
            index += RAW_END.len_utf8();
        } else if ch == SPLICE_START {
            index += ch.len_utf8();
            let start = index;
            while index < input.len() {
                let next = input[index..].chars().next().unwrap();
                if next == SPLICE_END {
                    break;
                }
                index += next.len_utf8();
            }
            out.push(Part::Splice(input[start..index].to_string()));
            index += SPLICE_END.len_utf8();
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
            out.push(Part::Raw(input[start..index].to_string()));
        }
    }
    if out.is_empty() && !bytes.is_empty() {
        out.push(Part::Raw(input.to_string()));
    }
    out
}

fn is_ident(kind: TokenKind) -> bool {
    kind == TokenKind::Ident
}

fn is_member_body(kinds: &[bool]) -> bool {
    kinds.last().copied().unwrap_or(false)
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

/// Keep the spelling in the definition module: linked imports use the
/// originating symbol ID, whose declaration spelling need not be in scope.
fn free_reference(
    model: &SemanticModel,
    module: ModuleId,
    scope: tsp_sema::ScopeId,
    name: &str,
) -> Option<(String, bool, Option<String>)> {
    let symbols = model.symbols();
    let value = symbols.lookup_value_in_scope(scope, name);
    let ty = symbols.lookup_type_in_scope(scope, name);
    if value.is_some() || ty.is_some() {
        return Some((name.to_string(), value.is_none(), None));
    }
    let exported = symbols.module_exports(module)?.named.get(name)?;
    for item in &model.modules().module(module).ast.items {
        if let ModuleItem::Export(decl) = item {
            if let ExportKind::Named(specifiers, Some(source)) = &decl.kind {
                if let Some(specifier) = specifiers.iter().find(|specifier| {
                    specifier.alias.as_ref().unwrap_or(&specifier.name).name == name
                }) {
                    return Some((
                        specifier.name.name.clone(),
                        exported.value.is_none(),
                        Some(source.clone()),
                    ));
                }
            }
        }
    }
    None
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
    site_id: u32,
    preserve: bool,
    edits: &mut HashMap<(u32, u32), String>,
) -> Option<(String, Binding)> {
    let name = token_text(token, text);
    if name.starts_with("__tsp_splice_") {
        return None;
    }
    let rename = (!preserve).then(|| format!("__tsp_hyg_{site_id}_{name}"));
    edits.insert(
        (token.span.start, token.span.end),
        rename.clone().unwrap_or_else(|| name.to_owned()),
    );
    Some((name.to_owned(), Binding { rename }))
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
