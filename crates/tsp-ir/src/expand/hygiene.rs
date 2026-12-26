//! Token-aware hygiene for macro quote fragments.
//!
//! Quote interpolation is wrapped by the evaluator with private-use markers so
//! this pass can distinguish quote-authored syntax from caller syntax.  We
//! replace splices with parseable placeholder identifiers, lex the combined
//! fragment, then rename only tokens that came from the quote itself.

use std::collections::HashMap;
use std::path::{Component, Path};

use tsp_diagnostics::SourceId;
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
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
    pub free_refs: Vec<(SymbolId, String)>,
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
    let mut free_refs: Vec<(SymbolId, String)> = Vec::new();
    let mut free_aliases: HashMap<SymbolId, String> = HashMap::new();
    let module_scope = model.analysis().module_scopes.get(&def_module).copied();
    let tokens_len = tokens.len();
    let mut i = 0usize;
    let mut scopes: Vec<HashMap<String, Binding>> = vec![HashMap::new()];
    let mut pending: Vec<(String, Binding)> = Vec::new();
    let mut brace_kinds: Vec<bool> = Vec::new();
    let mut match_depth = 0usize;
    let mut arrow_ranges: Vec<(usize, usize)> = Vec::new();
    // Precompute arrow parameter ranges and function parameter ranges.
    let mut param_ranges: Vec<(usize, usize, bool)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind == TokenKind::Arrow {
            if index > 0 && is_ident(tokens[index - 1].kind) {
                param_ranges.push((index - 1, index, false));
            } else if index > 0 && tokens[index - 1].kind == TokenKind::RightParen {
                if let Some(open) = matching_open(
                    &tokens,
                    index - 1,
                    TokenKind::LeftParen,
                    TokenKind::RightParen,
                ) {
                    param_ranges.push((open + 1, index - 1, false));
                    arrow_ranges.push((open + 1, index - 1));
                }
            }
        }
    }

    while i < tokens_len {
        let token = tokens[i];
        let kind = token.kind;
        let in_raw = raw_ranges
            .iter()
            .any(|(start, end)| token.span.start >= *start && token.span.end <= *end);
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
        if kind == TokenKind::Arrow {
            for (start, end, _) in &param_ranges {
                if *end + 1 == i {
                    for parameter in &tokens[*start..*end] {
                        if parameter.kind == TokenKind::Ident {
                            let name = token_text(parameter, &analysis).to_string();
                            let rename = format!("__tsp_hyg_{site_id}_{name}");
                            scopes.last_mut().unwrap().insert(
                                name,
                                Binding {
                                    rename: Some(rename),
                                },
                            );
                        }
                    }
                }
            }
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
                i = self::collect_variable_bindings(
                    &tokens,
                    i,
                    &analysis,
                    site_id,
                    scopes.last_mut().unwrap(),
                    &mut edits,
                );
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
                        matching_open(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
                    {
                        collect_parameters(
                            &tokens,
                            open + 1,
                            close,
                            &analysis,
                            site_id,
                            &mut pending,
                            &mut edits,
                        );
                        i = close + 1;
                        continue;
                    }
                }
            }
            if keyword == Keyword::Catch {
                if let Some(open) = tokens.get(i + 1..tokens_len).and_then(|rest| {
                    rest.iter()
                        .position(|t| t.kind == TokenKind::LeftParen)
                        .map(|p| p + i + 1)
                }) {
                    if let Some(close) =
                        matching_open(&tokens, open, TokenKind::LeftParen, TokenKind::RightParen)
                    {
                        if open + 1 < close && is_ident(tokens[open + 1].kind) {
                            add_binding(
                                &tokens[open + 1],
                                &analysis,
                                site_id,
                                &mut pending,
                                &mut edits,
                            );
                        }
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
        let is_param = param_ranges
            .iter()
            .any(|(start, end, _)| i >= *start && i < *end);
        if is_param {
            let next_is_colon = tokens
                .get(i + 1)
                .is_some_and(|t| t.kind == TokenKind::Colon);
            let prev_sep =
                i == 0 || matches!(tokens[i - 1].kind, TokenKind::LeftParen | TokenKind::Comma);
            if !next_is_colon || prev_sep {
                let binding = Binding {
                    rename: Some(format!("__tsp_hyg_{site_id}_{text}")),
                };
                edits.insert(
                    (token.span.start, token.span.end),
                    binding.rename.clone().unwrap(),
                );
                if arrow_ranges.iter().any(|(s, e)| i >= *s && i < *e) {
                    // Arrow body scopes are generally block-scoped.  For an
                    // expression body the binding still resolves conservatively
                    // for the remainder of this fragment.
                    pending.push((text.to_string(), binding));
                } else {
                    pending.push((text.to_string(), binding));
                }
                i += 1;
                continue;
            }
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
        if def_module != target_module {
            if let Some(scope) = module_scope {
                let resolved = model
                    .symbols()
                    .lookup_value(scope, text)
                    .or_else(|| model.symbols().lookup_type(scope, text));
                if let Some(symbol) = resolved {
                    let info = model.symbols().symbol(symbol);
                    if !model.modules().module(info.module).is_stdlib
                        && !matches!(info.kind, SymbolKind::TypeParameter | SymbolKind::Parameter)
                    {
                        let alias = free_aliases
                            .entry(symbol)
                            .or_insert_with(|| format!("__tsp_hyg_ref_{site_id}_{}", symbol.0))
                            .clone();
                        edits.insert((token.span.start, token.span.end), alias);
                        if !free_refs.iter().any(|(existing, _)| *existing == symbol) {
                            free_refs
                                .push((symbol, format!("__tsp_hyg_ref_{site_id}_{}", symbol.0)));
                        }
                    }
                }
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

fn collect_variable_bindings(
    tokens: &[tsp_syntax::Token],
    keyword_index: usize,
    text: &str,
    site_id: u32,
    scope: &mut HashMap<String, Binding>,
    edits: &mut HashMap<(u32, u32), String>,
) -> usize {
    let mut depth = 0i32;
    let mut expect_name = true;
    let mut in_type = false;
    let declaration_in_for = keyword_index > 0
        && tokens[keyword_index - 1].kind == TokenKind::LeftParen
        && keyword_index > 1
        && tokens[keyword_index - 2].kind == TokenKind::Keyword(Keyword::For);
    let mut index = keyword_index + 1;
    while index < tokens.len() {
        if (depth == 0 || declaration_in_for && depth == 1)
            && index > keyword_index + 1
            && tokens[index].preceded_by_newline
            && matches!(
                tokens[index].kind,
                TokenKind::Keyword(
                    Keyword::Const
                        | Keyword::Let
                        | Keyword::Using
                        | Keyword::Return
                        | Keyword::If
                        | Keyword::For
                        | Keyword::While
                )
            )
        {
            break;
        }
        match tokens[index].kind {
            TokenKind::LeftParen | TokenKind::LeftBrace | TokenKind::LeftBracket => depth += 1,
            TokenKind::RightParen | TokenKind::RightBrace | TokenKind::RightBracket => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            TokenKind::Semicolon if depth == 0 || declaration_in_for && depth == 1 => break,
            TokenKind::Comma if depth == 0 || declaration_in_for && depth == 1 => {
                expect_name = true;
                in_type = false;
            }
            TokenKind::Assign if depth == 0 => {
                expect_name = false;
                in_type = false;
            }
            TokenKind::Colon if (depth == 0 || declaration_in_for && depth == 1) && expect_name => {
                in_type = true;
            }
            _ => {}
        }
        if (depth == 0 || declaration_in_for && depth == 1)
            && expect_name
            && !in_type
            && tokens[index].kind == TokenKind::Ident
        {
            let name = token_text(&tokens[index], text).to_string();
            if name.starts_with("__tsp_splice_") {
                expect_name = false;
                index += 1;
                continue;
            }
            let rename = format!("__tsp_hyg_{site_id}_{name}");
            edits.insert(
                (tokens[index].span.start, tokens[index].span.end),
                rename.clone(),
            );
            scope.insert(
                name,
                Binding {
                    rename: Some(rename),
                },
            );
            expect_name = false;
        }
        index += 1;
    }
    index
}

fn collect_parameters(
    tokens: &[tsp_syntax::Token],
    start: usize,
    end: usize,
    text: &str,
    site_id: u32,
    pending: &mut Vec<(String, Binding)>,
    edits: &mut HashMap<(u32, u32), String>,
) {
    let mut depth = 0i32;
    let mut expect = true;
    for token in &tokens[start..end] {
        match token.kind {
            TokenKind::LeftParen | TokenKind::LeftBracket | TokenKind::LeftBrace => depth += 1,
            TokenKind::RightParen | TokenKind::RightBracket | TokenKind::RightBrace => depth -= 1,
            TokenKind::Comma if depth == 0 => expect = true,
            TokenKind::Colon if depth == 0 => expect = false,
            TokenKind::Ident if depth == 0 && expect => {
                let name = token_text(token, text).to_string();
                if name.starts_with("__tsp_splice_") {
                    expect = false;
                    continue;
                }
                pending.push((
                    name.clone(),
                    Binding {
                        rename: Some(format!("__tsp_hyg_{site_id}_{name}")),
                    },
                ));
                edits.insert(
                    (token.span.start, token.span.end),
                    format!("__tsp_hyg_{site_id}_{name}"),
                );
                expect = false;
            }
            _ => {}
        }
    }
}

fn add_binding(
    token: &tsp_syntax::Token,
    text: &str,
    site_id: u32,
    pending: &mut Vec<(String, Binding)>,
    edits: &mut HashMap<(u32, u32), String>,
) {
    let name = token_text(token, text).to_string();
    let rename = format!("__tsp_hyg_{site_id}_{name}");
    edits.insert((token.span.start, token.span.end), rename.clone());
    pending.push((
        name,
        Binding {
            rename: Some(rename),
        },
    ));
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
