//! Unified auto-import engine shared by completion and quick fixes.
//!
//! Candidates are collected from every embedded standard-library module and
//! from the other files in the workspace. The same context detection, matching
//! and import-edit planning is used for `textDocument/completion` and for the
//! unresolved-identifier quick fixes in `textDocument/codeAction`.

use crate::analysis::{self, SymbolKind};
use crate::server::{
    canonical_uri, doc_comment_markdown, ends_with_word, relative_module_specifier,
    uri::file_uri_path, uri::normalize_path, SemanticWorkspace, SymbolSnapshot,
};
use crate::stdlib_files;
use crate::text::LineIndex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use tsp::lexer::{Keyword, Punctuation, Token, TokenKind};
use tsp::stdlib::StdExportKind;
use tsp::Span;

/// The syntactic context a completion or quick fix is requested in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoImportContext {
    /// `@Plat|`, `@MyMac|`: only annotations and macros are valid.
    Annotation,
    /// `: Opt|`, `Map<String, JsonV|`, `implements Dis|`, ...: types.
    Type,
    /// `Cons|`, `abs|`, `new Abort|`, ...: ordinary values.
    Value,
}

/// Where a candidate export comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AutoImportSource {
    /// One of the embedded standard-library modules (`std`, `std/...`).
    Stdlib,
    /// Another module in the workspace, imported through a relative specifier.
    Workspace,
}

/// A symbol that can be brought into scope with an import edit.
#[derive(Debug, Clone)]
pub struct AutoImportCandidate {
    pub name: String,
    pub specifier: String,
    pub source: AutoImportSource,
    pub kind: u8,
    pub value_capable: bool,
    pub type_capable: bool,
    pub type_only: bool,
    pub annotation_or_macro: bool,
    pub documentation: Option<String>,
}

/// A single text edit that inserts or merges an import.
#[derive(Debug, Clone)]
pub struct ImportEdit {
    pub span: Span,
    pub new_text: String,
}

/// Collect every auto-importable export from the standard library and from the
/// other workspace modules.
pub(crate) fn collect_candidates(
    workspace: &SemanticWorkspace,
    current_uri: &str,
) -> Vec<AutoImportCandidate> {
    let mut candidates = Vec::new();
    collect_stdlib_candidates(&mut candidates);
    collect_workspace_candidates(workspace, current_uri, &mut candidates);
    candidates
}

/// Classify the completion position at `offset`.
pub fn context_at(source: &str, offset: usize) -> AutoImportContext {
    let offset = offset.min(source.len());
    if analysis::annotation_completion_prefix(source, offset).is_some() {
        return AutoImportContext::Annotation;
    }
    let prefix_start = analysis::word_prefix_start(source, offset);
    let before = source[..prefix_start].trim_end();
    if before.is_empty() || before.ends_with('.') {
        return AutoImportContext::Value;
    }
    if ends_with_word(before, "new") || ends_with_word(before, "instanceof") {
        return AutoImportContext::Value;
    }
    if ends_with_word(before, "implements")
        || ends_with_word(before, "extends")
        || ends_with_word(before, "as")
    {
        return AutoImportContext::Type;
    }
    if analysis::is_type_position(source, prefix_start) {
        return AutoImportContext::Type;
    }
    if before.ends_with('=') && statement_is_type_declaration(source, prefix_start) {
        return AutoImportContext::Type;
    }
    if inside_generic_type_arguments(source, prefix_start) {
        return AutoImportContext::Type;
    }
    if (before.ends_with('|') || before.ends_with('&'))
        && looks_like_type_union_member(source, prefix_start)
    {
        return AutoImportContext::Type;
    }
    AutoImportContext::Value
}

/// Whether `candidate` is valid in `context`.
pub fn context_matches(candidate: &AutoImportCandidate, context: AutoImportContext) -> bool {
    match context {
        AutoImportContext::Annotation => candidate.annotation_or_macro,
        AutoImportContext::Type => candidate.type_only || candidate.type_capable,
        AutoImportContext::Value => {
            candidate.value_capable && !candidate.type_only && !candidate.annotation_or_macro
        }
    }
}

/// Build the import edit needed to bring `candidate` into scope.
///
/// Existing `import { ... } from "..."` declarations for the same specifier are
/// merged in place (preserving the original quote style). Otherwise a new
/// import is inserted after the last top-level import, or after the file header
/// (shebang and leading comments) when the file has no imports yet.
pub fn plan_import_edit(source: &str, candidate: &AutoImportCandidate) -> ImportEdit {
    let imports = scan_imports(source);
    let needs_type_only = candidate.type_only;
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    if let Some(import) = imports.iter().find(|import| {
        import.source == candidate.specifier
            && import.named_open.is_some()
            && import.named_close.is_some()
            && (!import.is_type_only || needs_type_only)
    }) {
        let name = if needs_type_only && !import.is_type_only {
            format!("type {}", candidate.name)
        } else {
            candidate.name.clone()
        };
        if let Some(last_end) = import.last_named_end {
            return ImportEdit {
                span: Span::empty(last_end),
                new_text: format!(", {name}"),
            };
        }
        let open = import.named_open.expect("named import open brace");
        let close = import.named_close.expect("named import close brace");
        return ImportEdit {
            span: Span::new(open + 1, close),
            new_text: format!(" {name} "),
        };
    }

    let keyword = if needs_type_only {
        "import type"
    } else {
        "import"
    };
    let quote = imports.last().map(|import| import.quote).unwrap_or('"');
    let import_line = format!(
        "{keyword} {{ {} }} from {quote}{}{quote}",
        candidate.name, candidate.specifier
    );
    if let Some(last) = imports.iter().max_by_key(|import| import.span.end) {
        let insertion = insertion_after_import(source, last);
        let leading = if insertion.leading_newline {
            newline
        } else {
            ""
        };
        return ImportEdit {
            span: Span::empty(insertion.offset),
            new_text: format!("{leading}{import_line}{newline}"),
        };
    }

    let header_end = header_end(source);
    let leading = if header_end > 0
        && !source[..header_end].ends_with('\n')
        && !source[..header_end].ends_with('\r')
    {
        newline
    } else {
        ""
    };
    ImportEdit {
        span: Span::empty(header_end),
        new_text: format!("{leading}{import_line}{newline}"),
    }
}

/// Build the LSP completion items for every matching auto-import candidate.
pub(crate) fn completion_items(
    workspace: &SemanticWorkspace,
    current_uri: &str,
    source: &str,
    line_index: &LineIndex,
    offset: usize,
) -> Vec<Value> {
    let offset = offset.min(source.len());
    if !source.is_char_boundary(offset) {
        return Vec::new();
    }
    if analysis::offset_inside_string_or_comment(source, offset) {
        return Vec::new();
    }
    let prefix_start = analysis::word_prefix_start(source, offset);
    if analysis::completion_receiver(source, prefix_start).0 {
        return Vec::new();
    }
    let prefix = &source[prefix_start..offset];
    if prefix.is_empty() || inside_import_declaration(source, offset) {
        return Vec::new();
    }

    let context = context_at(source, offset);
    let bound = workspace
        .snapshot(current_uri)
        .map(|snapshot| bound_names(snapshot, offset))
        .unwrap_or_default();
    if bound.contains(prefix) {
        // The identifier the user is typing already resolves to an in-scope
        // binding or import; importing another symbol with the same spelling
        // would only be shadowed by it.
        return Vec::new();
    }
    let prefix_lower = prefix.to_lowercase();
    let prefix_span = Span::new(prefix_start, offset);
    let mut candidates = collect_candidates(workspace, current_uri);
    candidates.sort_by(|left, right| {
        candidate_sort_key(left, prefix).cmp(&candidate_sort_key(right, prefix))
    });

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for candidate in candidates {
        if bound.contains(&candidate.name)
            || !context_matches(&candidate, context)
            || !candidate.name.to_lowercase().starts_with(&prefix_lower)
            || !seen.insert((candidate.name.clone(), candidate.specifier.clone()))
        {
            continue;
        }
        let edit = plan_import_edit(source, &candidate);
        let exact = candidate.name.starts_with(prefix);
        let source_rank = match candidate.source {
            AutoImportSource::Stdlib => 0,
            AutoImportSource::Workspace => 1,
        };
        let sort_text = format!(
            "~{source_rank}{}{}:{}",
            if exact { 0 } else { 1 },
            candidate.name,
            candidate.specifier
        );
        let detail = format!("Auto import from \"{}\"", candidate.specifier);
        let mut item = json!({
            "label": candidate.name,
            "kind": candidate.kind,
            "detail": detail,
            "sortText": sort_text,
        });
        if let Some(documentation) = &candidate.documentation {
            item["documentation"] = json!({
                "kind": "markdown",
                "value": documentation,
            });
        }

        let insertion_at_prefix =
            edit.span.start == edit.span.end && edit.span.start == prefix_start;
        let overlaps_prefix = edit.span.start < offset && edit.span.end > prefix_start;
        if insertion_at_prefix {
            // The import insertion starts exactly where the prefix replacement
            // starts. Emit one combined edit so the two ranges never overlap.
            item["textEdit"] = json!({
                "range": range_json(line_index, source, prefix_span),
                "newText": format!("{}{}", edit.new_text, candidate.name),
            });
        } else if overlaps_prefix {
            continue;
        } else {
            item["textEdit"] = json!({
                "range": range_json(line_index, source, prefix_span),
                "newText": candidate.name,
            });
            item["additionalTextEdits"] = json!([{
                "range": range_json(line_index, source, edit.span),
                "newText": edit.new_text,
            }]);
        }
        items.push(item);
    }
    items
}

fn candidate_sort_key<'a>(
    candidate: &'a AutoImportCandidate,
    prefix: &str,
) -> (u8, u8, &'a str, &'a str) {
    (
        match candidate.source {
            AutoImportSource::Stdlib => 0,
            AutoImportSource::Workspace => 1,
        },
        if candidate.name.starts_with(prefix) {
            0
        } else {
            1
        },
        candidate.name.as_str(),
        candidate.specifier.as_str(),
    )
}

fn collect_stdlib_candidates(candidates: &mut Vec<AutoImportCandidate>) {
    for (specifier, _) in tsp::stdlib_sources::sources() {
        let Some(exports) = tsp::stdlib::module_exports(specifier) else {
            continue;
        };
        let file = stdlib_files::file(specifier);
        for export in exports {
            if tsp::stdlib::PRELUDE_VALUES.contains(&export.name) {
                continue;
            }
            let (has_value, has_type, has_annotation) = match export.kind {
                StdExportKind::Type => (false, true, false),
                StdExportKind::Value => (true, false, false),
                StdExportKind::TypeAndValue => (true, true, false),
                StdExportKind::BuiltinMacro | StdExportKind::MetaAnnotation => (false, false, true),
            };
            let kind = file
                .and_then(|file| file.declaration_kind(export.name))
                .map(declaration_kind_completion_kind)
                .unwrap_or_else(|| std_export_completion_kind(export));
            let documentation = file.and_then(|file| {
                let span = file.declaration_span(export.name)?;
                file.documentation_at(span.start)
            });
            candidates.push(AutoImportCandidate {
                name: export.name.to_owned(),
                specifier: specifier.to_owned(),
                source: AutoImportSource::Stdlib,
                kind,
                value_capable: has_value,
                type_capable: has_type,
                type_only: has_type && !has_value,
                annotation_or_macro: has_annotation,
                documentation,
            });
        }
    }
}

fn collect_workspace_candidates(
    workspace: &SemanticWorkspace,
    current_uri: &str,
    candidates: &mut Vec<AutoImportCandidate>,
) {
    if current_uri
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("tsp"))
    {
        return;
    }
    let Some(from_path) = file_uri_path(current_uri) else {
        return;
    };
    let from_path = normalize_path(&from_path);
    let current_canonical = canonical_uri(current_uri);
    let mut uris = workspace.snapshots.keys().cloned().collect::<Vec<_>>();
    uris.sort();
    for uri in uris {
        if canonical_uri(&uri) == current_canonical {
            continue;
        }
        let Some(snapshot) = workspace.snapshots.get(&uri) else {
            continue;
        };
        let Some(target_path) = file_uri_path(&uri) else {
            continue;
        };
        let target_path = normalize_path(&target_path);
        if is_stdlib_declaration_path(&target_path) {
            continue;
        }
        let Some(specifier) = relative_module_specifier(&from_path, &target_path) else {
            continue;
        };
        for (name, export) in workspace_exports(snapshot) {
            let type_only = export.has_type && !export.has_value;
            candidates.push(AutoImportCandidate {
                name,
                specifier: specifier.clone(),
                source: AutoImportSource::Workspace,
                kind: export.kind.unwrap_or(if type_only { 8 } else { 6 }),
                value_capable: export.has_value,
                type_capable: export.has_type,
                type_only,
                annotation_or_macro: export.has_annotation,
                documentation: export.documentation,
            });
        }
    }
}

fn is_stdlib_declaration_path(path: &Path) -> bool {
    if !path.to_string_lossy().ends_with(".d.tsp") {
        return false;
    }
    let components = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    components
        .windows(2)
        .any(|pair| pair[0] == "stdlib" && pair[1] == "std")
}

#[derive(Default)]
struct WorkspaceExport {
    has_value: bool,
    has_type: bool,
    has_annotation: bool,
    kind: Option<u8>,
    documentation: Option<String>,
}

fn workspace_exports(snapshot: &SymbolSnapshot) -> BTreeMap<String, WorkspaceExport> {
    let mut exports = BTreeMap::<String, WorkspaceExport>::new();
    for binding in &snapshot.analysis.exports {
        if binding.name == "*" || binding.name == "default" || !is_identifier(&binding.name) {
            continue;
        }
        let export = exports.entry(binding.name.clone()).or_default();
        if let Some(declaration) = binding
            .declaration_index
            .and_then(|index| snapshot.analysis.declarations.get(index))
        {
            if binding.is_type_only {
                export.has_type = true;
            } else {
                apply_declaration_role(export, declaration.kind);
            }
            export
                .kind
                .get_or_insert_with(|| declaration.kind.completion_kind());
            if export.documentation.is_none() {
                export.documentation =
                    doc_comment_markdown(&snapshot.text, declaration.full_span.start);
            }
            continue;
        }
        if binding.is_type_only {
            export.has_type = true;
            export.kind.get_or_insert(8);
        } else {
            export.has_value = true;
            export.kind.get_or_insert(6);
        }
    }
    exports
}

fn apply_declaration_role(export: &mut WorkspaceExport, kind: SymbolKind) {
    match kind {
        SymbolKind::Annotation | SymbolKind::Macro => export.has_annotation = true,
        SymbolKind::Interface | SymbolKind::TypeAlias => export.has_type = true,
        SymbolKind::Class | SymbolKind::Enum => {
            export.has_value = true;
            export.has_type = true;
        }
        SymbolKind::Namespace | SymbolKind::Module => export.has_value = true,
        _ => export.has_value = true,
    }
}

fn declaration_kind_completion_kind(kind: stdlib_files::DeclarationKind) -> u8 {
    use stdlib_files::DeclarationKind;
    match kind {
        DeclarationKind::Class => 7,
        DeclarationKind::Interface | DeclarationKind::TypeAlias => 8,
        DeclarationKind::Enum => 13,
        DeclarationKind::Annotation => 26,
        DeclarationKind::Macro => 27,
        DeclarationKind::Function => 3,
        DeclarationKind::Const => 21,
        DeclarationKind::Let => 6,
        DeclarationKind::Namespace => 9,
        DeclarationKind::Export => 6,
    }
}

fn std_export_completion_kind(export: &tsp::stdlib::StdExport) -> u8 {
    match export.kind {
        StdExportKind::Type => 8,
        StdExportKind::Value => {
            if export.namespace {
                9
            } else {
                6
            }
        }
        StdExportKind::TypeAndValue => {
            if export.constructible {
                7
            } else if export.enum_members.is_some() {
                13
            } else {
                8
            }
        }
        StdExportKind::BuiltinMacro => 27,
        StdExportKind::MetaAnnotation => 26,
    }
}

fn bound_names(snapshot: &SymbolSnapshot, offset: usize) -> HashSet<String> {
    let mut names = HashSet::new();
    for declaration in &snapshot.analysis.declarations {
        if !declaration.lexical || declaration.member {
            continue;
        }
        if !(declaration.scope.start <= offset && offset <= declaration.scope.end) {
            continue;
        }
        names.insert(declaration.name.clone());
        if let Some(imported) = declaration.imported_name.as_deref() {
            if imported != "*" {
                names.insert(imported.to_owned());
            }
        }
    }
    names
}

fn inside_generic_type_arguments(source: &str, prefix_start: usize) -> bool {
    let Ok(tokens) = tsp::lexer::tokenize(&source[..prefix_start]) else {
        return false;
    };
    let mut opens = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::Punctuation(Punctuation::Less) => opens.push(index),
            TokenKind::Punctuation(Punctuation::Greater) => {
                opens.pop();
            }
            TokenKind::Punctuation(
                Punctuation::Semicolon | Punctuation::LeftBrace | Punctuation::RightBrace,
            ) => opens.clear(),
            _ => {}
        }
    }
    let Some(&open) = opens.last() else {
        return false;
    };
    let Some(previous) = open.checked_sub(1).and_then(|index| tokens.get(index)) else {
        return false;
    };
    match &previous.kind {
        TokenKind::Identifier => {
            previous.text.chars().next().is_some_and(char::is_uppercase)
                || is_type_context_before(source, previous.span.start)
        }
        TokenKind::Punctuation(Punctuation::Greater) => true,
        TokenKind::Keyword(_) => is_type_context_before(source, previous.span.start),
        _ => false,
    }
}

fn is_type_context_before(source: &str, offset: usize) -> bool {
    let before = source[..offset.min(source.len())].trim_end();
    if ends_with_word(before, "implements")
        || ends_with_word(before, "extends")
        || ends_with_word(before, "as")
    {
        return true;
    }
    analysis::is_type_position(source, offset) || before.ends_with(':')
}

fn looks_like_type_union_member(source: &str, prefix_start: usize) -> bool {
    let before = source[..prefix_start].trim_end();
    if !(before.ends_with('|') || before.ends_with('&')) {
        return false;
    }
    let operator_start = before.len() - 1;
    let Ok(tokens) = tsp::lexer::tokenize(&before[..operator_start]) else {
        return statement_is_type_declaration(source, operator_start);
    };
    let Some(previous) = tokens
        .iter()
        .rev()
        .find(|token| token.kind != TokenKind::Eof)
    else {
        return statement_is_type_declaration(source, operator_start);
    };
    match &previous.kind {
        TokenKind::Identifier => previous.text.chars().next().is_some_and(char::is_uppercase),
        TokenKind::Punctuation(
            Punctuation::Greater | Punctuation::RightParen | Punctuation::RightBracket,
        ) => true,
        TokenKind::Keyword(Keyword::Null | Keyword::Void | Keyword::Never | Keyword::Unknown) => {
            true
        }
        TokenKind::Punctuation(Punctuation::Assign) => {
            statement_is_type_declaration(source, operator_start)
        }
        _ => false,
    }
}

fn statement_is_type_declaration(source: &str, offset: usize) -> bool {
    let start = source[..offset.min(source.len())]
        .rfind([';', '{', '}'])
        .map_or(0, |index| index + 1);
    let mut rest = source[start..offset.min(source.len())].trim_start();
    loop {
        let trimmed = ["export ", "default ", "declare ", "abstract "]
            .into_iter()
            .find_map(|modifier| rest.strip_prefix(modifier))
            .map(str::trim_start);
        match trimmed {
            Some(next) if next != rest => rest = next,
            _ => break,
        }
    }
    rest.starts_with("type ") || rest.starts_with("interface ")
}

fn range_json(line_index: &LineIndex, source: &str, span: Span) -> Value {
    let (start_line, start_character) = line_index.position(source, span.start);
    let (end_line, end_character) = line_index.position(source, span.end);
    json!({
        "start": { "line": start_line, "character": start_character },
        "end": { "line": end_line, "character": end_character },
    })
}

fn is_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first == '_' || first == '$' || unicode_ident::is_xid_start(first))
        && characters.all(|character| {
            character == '_' || character == '$' || unicode_ident::is_xid_continue(character)
        })
}

#[derive(Debug, Clone)]
struct ImportInfo {
    span: Span,
    source: String,
    quote: char,
    is_type_only: bool,
    named_open: Option<usize>,
    named_close: Option<usize>,
    last_named_end: Option<usize>,
}

fn scan_imports(source: &str) -> Vec<ImportInfo> {
    let Ok(tokens) = tsp::lexer::tokenize(source) else {
        return Vec::new();
    };
    let mut imports = Vec::new();
    let mut index = 0;
    let mut depth = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        match token.kind {
            TokenKind::Punctuation(
                Punctuation::LeftBrace | Punctuation::LeftParen | Punctuation::LeftBracket,
            ) => {
                depth += 1;
                index += 1;
                continue;
            }
            TokenKind::Punctuation(
                Punctuation::RightBrace | Punctuation::RightParen | Punctuation::RightBracket,
            ) => {
                depth = depth.saturating_sub(1);
                index += 1;
                continue;
            }
            TokenKind::Eof => break,
            _ => {}
        }
        if depth != 0 || token.kind != TokenKind::Keyword(Keyword::Import) {
            index += 1;
            continue;
        }
        if matches!(
            tokens.get(index + 1).map(|token| &token.kind),
            Some(TokenKind::Punctuation(
                Punctuation::LeftParen | Punctuation::Dot
            ))
        ) {
            index += 1;
            continue;
        }
        match parse_import_declaration(source, &tokens, index) {
            Some((import, next)) => {
                imports.push(import);
                index = next;
            }
            None => index += 1,
        }
    }
    imports
}

fn parse_import_declaration(
    source: &str,
    tokens: &[Token],
    start: usize,
) -> Option<(ImportInfo, usize)> {
    let mut cursor = start + 1;
    let mut is_type_only = false;
    if matches!(
        tokens.get(cursor).map(|token| &token.kind),
        Some(TokenKind::Keyword(Keyword::Type))
    ) {
        let next = tokens.get(cursor + 1).map(|token| &token.kind);
        if !matches!(
            next,
            Some(TokenKind::Keyword(Keyword::From | Keyword::As))
                | Some(TokenKind::Punctuation(Punctuation::Comma))
        ) {
            is_type_only = true;
            cursor += 1;
        }
    }

    if let Some(token) = tokens.get(cursor) {
        if token.kind == TokenKind::String {
            let quote = quote_char(source, token.span)?;
            return Some((
                ImportInfo {
                    span: Span::new(tokens[start].span.start, token.span.end),
                    source: token.text.clone(),
                    quote,
                    is_type_only,
                    named_open: None,
                    named_close: None,
                    last_named_end: None,
                },
                cursor + 1,
            ));
        }
    }

    let mut named_open = None;
    let mut named_close = None;
    let mut last_named_end = None;
    loop {
        let token = tokens.get(cursor)?;
        match &token.kind {
            TokenKind::Keyword(Keyword::From) => break,
            TokenKind::Punctuation(Punctuation::LeftBrace) => {
                let open = token.span.start;
                let mut brace_depth = 1usize;
                let mut inner = cursor + 1;
                let mut last_end = None;
                while inner < tokens.len() && brace_depth > 0 {
                    let inner_token = &tokens[inner];
                    match inner_token.kind {
                        TokenKind::Punctuation(Punctuation::LeftBrace) => brace_depth += 1,
                        TokenKind::Punctuation(Punctuation::RightBrace) => {
                            brace_depth -= 1;
                            if brace_depth == 0 {
                                break;
                            }
                        }
                        TokenKind::Identifier
                        | TokenKind::Keyword(_)
                        | TokenKind::String
                        | TokenKind::Int
                        | TokenKind::Float
                            if brace_depth == 1 =>
                        {
                            last_end = Some(inner_token.span.end);
                        }
                        _ => {}
                    }
                    inner += 1;
                }
                if brace_depth != 0 {
                    return None;
                }
                named_open = Some(open);
                named_close = Some(tokens[inner].span.start);
                last_named_end = last_end;
                cursor = inner + 1;
            }
            TokenKind::Punctuation(Punctuation::Star) => {
                cursor += 1;
                if matches!(
                    tokens.get(cursor).map(|token| &token.kind),
                    Some(TokenKind::Keyword(Keyword::As))
                ) {
                    cursor += 1;
                }
                cursor += 1;
            }
            TokenKind::Punctuation(Punctuation::Comma) => cursor += 1,
            TokenKind::Identifier | TokenKind::Keyword(_) | TokenKind::String => cursor += 1,
            _ => return None,
        }
    }
    let source_token = tokens.get(cursor + 1)?;
    if source_token.kind != TokenKind::String {
        return None;
    }
    let quote = quote_char(source, source_token.span)?;
    let mut end = source_token.span.end;
    let mut next = cursor + 2;
    if matches!(
        tokens.get(next).map(|token| &token.kind),
        Some(TokenKind::Punctuation(Punctuation::Semicolon))
    ) {
        end = tokens[next].span.end;
        next += 1;
    }
    Some((
        ImportInfo {
            span: Span::new(tokens[start].span.start, end),
            source: source_token.text.clone(),
            quote,
            is_type_only,
            named_open,
            named_close,
            last_named_end,
        },
        next,
    ))
}

fn quote_char(source: &str, span: Span) -> Option<char> {
    match source.as_bytes().get(span.start)? {
        b'"' => Some('"'),
        b'\'' => Some('\''),
        _ => None,
    }
}

fn inside_import_declaration(source: &str, offset: usize) -> bool {
    scan_imports(source)
        .iter()
        .any(|import| import.span.start <= offset && offset <= import.span.end)
}

struct Insertion {
    offset: usize,
    leading_newline: bool,
}

fn insertion_after_import(source: &str, import: &ImportInfo) -> Insertion {
    let bytes = source.as_bytes();
    let mut cursor = import.span.end;
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if source[cursor..].starts_with("//") {
        cursor = source[cursor..]
            .find('\n')
            .map_or(source.len(), |index| cursor + index + 1);
    } else if source[cursor..].starts_with("/*") {
        if let Some(close) = source[cursor + 2..].find("*/") {
            cursor += 2 + close + 2;
            while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                cursor += 1;
            }
        }
    }
    if source[cursor..].starts_with("\r\n") {
        Insertion {
            offset: cursor + 2,
            leading_newline: false,
        }
    } else if source[cursor..].starts_with('\n') {
        Insertion {
            offset: cursor + 1,
            leading_newline: false,
        }
    } else if cursor >= source.len() {
        Insertion {
            offset: cursor,
            leading_newline: true,
        }
    } else {
        Insertion {
            offset: import.span.end,
            leading_newline: true,
        }
    }
}

fn header_end(source: &str) -> usize {
    let bytes = source.as_bytes();
    let mut cursor = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    if source[cursor..].starts_with("#!") {
        cursor = source[cursor..]
            .find('\n')
            .map_or(source.len(), |index| cursor + index + 1);
    }
    loop {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if source[cursor..].starts_with("//") {
            cursor = source[cursor..]
                .find('\n')
                .map_or(source.len(), |index| cursor + index + 1);
            continue;
        }
        if source[cursor..].starts_with("/*") {
            match source[cursor + 2..].find("*/") {
                Some(close) => {
                    cursor += 2 + close + 2;
                    continue;
                }
                None => return source.len(),
            }
        }
        break;
    }
    cursor
}
