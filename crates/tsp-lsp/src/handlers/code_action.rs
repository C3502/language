//! `textDocument/codeAction` quick fixes that import unresolved names.
//!
//! Unresolved-value (`E2008`) and unresolved-type (`E2009`) diagnostics are
//! matched against exports of the embedded standard library and every other
//! non-stdlib module in the workspace. The identifier comes from the primary
//! diagnostic label span (falling back to structural checks rather than
//! English message prefixes), and the module AST is reused from the cached
//! semantic model. Missing imports merge into an existing named import from
//! the same specifier when possible; type slots create `import type`.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};
use tsp_diagnostics::{Diagnostic, SourceId, Span};
use tsp_sema::SemanticModel;
use tsp_syntax::ast::{
    Declaration, ImportDeclaration, ModuleItem, NamespaceItem, SourceFile, StmtKind,
};

use crate::handlers::import_candidates::{
    semantic_workspace_candidates, ExportFlags, WorkspaceCandidate,
};
use crate::handlers::rename::is_valid_identifier;
use crate::handlers::uri_param;
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Value,
    Type,
}

pub(crate) struct StdCandidate {
    pub(crate) specifier: &'static str,
    pub(crate) value: bool,
    pub(crate) ty: bool,
}

/// Handles `textDocument/codeAction`.
pub fn code_action(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return json!([]);
    };
    let Some(range) = range_param(params) else {
        return json!([]);
    };
    let Some(text) = workspace.text_arc(uri) else {
        return json!([]);
    };
    let Some(current_path) = workspace.path(uri).map(str::to_string) else {
        return json!([]);
    };
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let requested_start = line_index.offset(&text, range.start);
    let requested_end = line_index.offset(&text, range.end);

    let missing = missing_diagnostics(workspace, uri, &text, requested_start, requested_end);
    let mut actions = Vec::new();
    if !missing.is_empty() {
        let wanted: Vec<String> = missing.iter().map(|(name, _)| name.clone()).collect();
        let workspace_candidates = workspace_candidates(workspace, uri, &current_path, &wanted);
        if let Some(ast) = cached_ast(workspace, uri, &current_path) {
            let mut seen: HashSet<(String, String)> = HashSet::new();
            for (name, slot) in &missing {
                let mut candidates: Vec<(String, bool, bool)> = Vec::new();
                for entry in stdlib_exports().get(name).into_iter().flatten() {
                    candidates.push((entry.specifier.to_string(), entry.value, entry.ty));
                }
                for module in &workspace_candidates {
                    if module.path == current_path {
                        continue;
                    }
                    if let Some(&(value, ty)) = module.exports.get(name) {
                        if let Some(specifier) = relative_specifier(&current_path, &module.path) {
                            candidates.push((specifier, value, ty));
                        }
                    }
                }
                candidates.sort_by(|left, right| left.0.cmp(&right.0));
                candidates.dedup_by(|left, right| left.0 == right.0);
                for (specifier, has_value, has_ty) in candidates {
                    let slot_ok = match slot {
                        Slot::Value => has_value,
                        Slot::Type => has_ty,
                    };
                    if !slot_ok || !seen.insert((name.clone(), specifier.clone())) {
                        continue;
                    }
                    let Some((edit_range, new_text)) =
                        build_import_edit(&ast.items, &text, &line_index, name, &specifier, *slot)
                    else {
                        continue;
                    };
                    actions.push(json!({
                        "title": format!("Import '{name}' from \"{specifier}\""),
                        "kind": "quickfix",
                        "edit": {
                            "changes": {
                                uri: [{
                                    "range": edit_range.to_json(),
                                    "newText": new_text,
                                }],
                            },
                        },
                    }));
                }
            }
        }
    }
    actions.extend(unused_code_actions(
        workspace,
        uri,
        &text,
        &line_index,
        &current_path,
        requested_start,
        requested_end,
    ));
    json!(actions)
}

fn unused_code_actions(
    workspace: &mut Workspace,
    uri: &str,
    text: &str,
    line_index: &LineIndex,
    current_path: &str,
    requested_start: u32,
    requested_end: u32,
) -> Vec<Value> {
    let hints = crate::handlers::unused::collect_unused_hints_for_workspace(workspace, uri);
    if hints.is_empty() {
        return Vec::new();
    }
    let Some(ast) = cached_ast(workspace, uri, current_path) else {
        return Vec::new();
    };
    let unused_import_spans: HashSet<Span> = hints
        .iter()
        .filter(|hint| hint.code == "unused-import")
        .map(|hint| hint.name_span)
        .collect();
    let mut actions = Vec::new();
    for hint in &hints {
        if !overlaps(
            hint.name_span.start,
            hint.name_span.end,
            requested_start,
            requested_end,
        ) {
            continue;
        }
        match hint.code {
            "unused-import" => {
                let Some((start, end)) =
                    import_removal_edit(&ast.items, text, hint.name_span, &unused_import_spans)
                else {
                    continue;
                };
                let range = line_index.range(text, start, end);
                actions.push(json!({
                    "title": format!("Remove unused import `{}`", hint.name),
                    "kind": "quickfix",
                    "edit": {
                        "changes": {
                            uri: [{
                                "range": range.to_json(),
                                "newText": "",
                            }],
                        },
                    },
                }));
            }
            "unused-parameter" => {
                let range = line_index.range(text, hint.name_span.start, hint.name_span.end);
                actions.push(json!({
                    "title": format!("Prefix `{}` with `_`", hint.name),
                    "kind": "quickfix",
                    "edit": {
                        "changes": {
                            uri: [{
                                "range": range.to_json(),
                                "newText": format!("_{}", hint.name),
                            }],
                        },
                    },
                }));
            }
            _ => {}
        }
    }
    actions
}

struct ImportBinding<'a> {
    span: Span,
    kind: ImportBindingKind<'a>,
}

enum ImportBindingKind<'a> {
    Default,
    Namespace,
    Named(&'a tsp_syntax::ast::ImportSpecifier),
}

fn import_bindings<'a>(declaration: &'a ImportDeclaration) -> Vec<ImportBinding<'a>> {
    let Some(clause) = &declaration.clause else {
        return Vec::new();
    };
    let mut bindings = Vec::new();
    if let Some(default) = &clause.default {
        bindings.push(ImportBinding {
            span: default.span,
            kind: ImportBindingKind::Default,
        });
    }
    if let Some(namespace) = &clause.namespace {
        bindings.push(ImportBinding {
            span: namespace.span,
            kind: ImportBindingKind::Namespace,
        });
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            let local = specifier.alias.as_ref().unwrap_or(&specifier.name);
            bindings.push(ImportBinding {
                span: local.span,
                kind: ImportBindingKind::Named(specifier),
            });
        }
    }
    bindings
}

fn find_import_declaration(items: &[ModuleItem], span: Span) -> Option<&ImportDeclaration> {
    for item in items {
        match item {
            ModuleItem::Import(declaration) => {
                if declaration.span.start <= span.start && span.end <= declaration.span.end {
                    return Some(declaration);
                }
            }
            ModuleItem::Statement(statement) => {
                if let StmtKind::Decl(declaration) = &statement.kind {
                    if let Declaration::Namespace(namespace) = declaration.as_ref() {
                        if let Some(found) = find_import_in_namespace_items(&namespace.items, span)
                        {
                            return Some(found);
                        }
                    }
                }
            }
            ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => {}
        }
    }
    None
}

fn find_import_in_namespace_items(
    items: &[NamespaceItem],
    span: Span,
) -> Option<&ImportDeclaration> {
    for item in items {
        match item {
            NamespaceItem::Import(declaration) => {
                if declaration.span.start <= span.start && span.end <= declaration.span.end {
                    return Some(declaration);
                }
            }
            NamespaceItem::Statement(statement) => {
                if let StmtKind::Decl(declaration) = &statement.kind {
                    if let Declaration::Namespace(namespace) = declaration.as_ref() {
                        if let Some(found) = find_import_in_namespace_items(&namespace.items, span)
                        {
                            return Some(found);
                        }
                    }
                }
            }
            NamespaceItem::Export(_) => {}
        }
    }
    None
}

fn import_removal_edit(
    items: &[ModuleItem],
    text: &str,
    binding_span: Span,
    unused_spans: &HashSet<Span>,
) -> Option<(u32, u32)> {
    let declaration = find_import_declaration(items, binding_span)?;
    let bindings = import_bindings(declaration);
    let binding = bindings
        .iter()
        .find(|binding| binding.span == binding_span)?;
    let all_unused = bindings
        .iter()
        .all(|binding| unused_spans.contains(&binding.span));
    if bindings.len() == 1 || all_unused {
        return whole_import_removal(text, declaration.span);
    }
    let clause = declaration.clause.as_ref()?;
    match &binding.kind {
        ImportBindingKind::Named(specifier) => {
            remove_named_specifier(text, clause.default.is_some(), specifier)
        }
        ImportBindingKind::Default => {
            if let Some(named) = &clause.named {
                let first = named.first()?;
                let brace = text[..first.span.start as usize].rfind('{')?;
                Some((binding.span.start, brace as u32))
            } else if let Some(namespace) = &clause.namespace {
                let star = text[..namespace.span.start as usize].rfind('*')?;
                Some((binding.span.start, star as u32))
            } else {
                whole_import_removal(text, declaration.span)
            }
        }
        ImportBindingKind::Namespace => {
            if clause.default.is_some() {
                let star = text[..binding.span.start as usize].rfind('*')?;
                let before_star = text[..star].trim_end();
                let comma = before_star.rfind(',')?;
                Some((comma as u32, binding.span.end))
            } else {
                whole_import_removal(text, declaration.span)
            }
        }
    }
}

fn remove_named_specifier(
    text: &str,
    has_default: bool,
    specifier: &tsp_syntax::ast::ImportSpecifier,
) -> Option<(u32, u32)> {
    let start = specifier.span.start as usize;
    let end = specifier.span.end as usize;
    let bytes = text.as_bytes();
    let mut after = end;
    while matches!(bytes.get(after), Some(b' ' | b'\t' | b'\r')) {
        after += 1;
    }
    if bytes.get(after) == Some(&b',') {
        after += 1;
        while matches!(bytes.get(after), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            after += 1;
        }
        return Some((start as u32, after as u32));
    }
    let mut before = start;
    while before > 0 && matches!(bytes[before - 1], b' ' | b'\t' | b'\r') {
        before -= 1;
    }
    if before > 0 && bytes[before - 1] == b',' {
        return Some(((before - 1) as u32, end as u32));
    }
    // Last remaining named specifier next to a default binding.
    if has_default {
        let brace = text[..start].rfind('{')?;
        let close = text[end..].find('}')? + end;
        let before_brace = text[..brace].trim_end();
        let comma = before_brace.rfind(',')?;
        return Some((comma as u32, (close + 1) as u32));
    }
    None
}

fn whole_import_removal(text: &str, span: Span) -> Option<(u32, u32)> {
    let bytes = text.as_bytes();
    let decl_start = span.start as usize;
    let mut decl_end = span.end as usize;
    while matches!(bytes.get(decl_end), Some(b' ' | b'\t')) {
        decl_end += 1;
    }
    if bytes.get(decl_end) == Some(&b';') {
        decl_end += 1;
    }
    let line_start = text[..decl_start]
        .rfind('\n')
        .map_or(0, |position| position + 1);
    let starts_line = text[line_start..decl_start]
        .chars()
        .all(|ch| ch == ' ' || ch == '\t');
    let mut after = decl_end;
    while matches!(bytes.get(after), Some(b' ' | b'\t' | b'\r')) {
        after += 1;
    }
    if bytes.get(after) == Some(&b'\n') {
        if starts_line {
            return Some((line_start as u32, (after + 1) as u32));
        }
        return Some((decl_start as u32, (after + 1) as u32));
    }
    if starts_line {
        Some((line_start as u32, decl_end as u32))
    } else {
        Some((decl_start as u32, decl_end as u32))
    }
}

/// Returns the cached AST for the module backing `uri`.
fn cached_ast(workspace: &mut Workspace, uri: &str, current_path: &str) -> Option<Arc<SourceFile>> {
    let model = workspace.analysis(uri)?;
    model
        .modules()
        .iter()
        .find(|module| module.path == current_path)
        .map(|module| Arc::clone(&module.ast))
}

/// Collects unresolved-name diagnostics overlapping the requested range.
fn missing_diagnostics(
    workspace: &mut Workspace,
    uri: &str,
    source_text: &str,
    requested_start: u32,
    requested_end: u32,
) -> Vec<(String, Slot)> {
    let mut missing: Vec<(String, Slot)> = Vec::new();
    let Some(model) = workspace.analysis(uri) else {
        return missing;
    };
    let entry = model.modules().module(model.modules().entry);
    let source_id = entry.source_id;
    for diagnostic in model.diagnostics() {
        let Some(span) = primary_span(&diagnostic, source_id) else {
            continue;
        };
        if !overlaps(span.start, span.end, requested_start, requested_end) {
            continue;
        }
        let Some((name, slot)) = missing_from_diagnostic(&diagnostic, source_text, source_id)
        else {
            continue;
        };
        if !missing.iter().any(|(existing, _)| existing == &name) {
            missing.push((name, slot));
        }
    }
    missing
}

/// Collects export flags for every non-stdlib module reachable from the
/// current entry, from open documents, and from the bounded workspace walk.
pub(crate) fn workspace_candidates(
    workspace: &mut Workspace,
    current_uri: &str,
    current_path: &str,
    wanted: &[String],
) -> Vec<WorkspaceCandidate> {
    let mut candidates =
        semantic_workspace_candidates(workspace, current_uri, current_path, |name| {
            wanted.iter().any(|wanted| wanted == name)
        });
    let mut seen_paths: HashSet<String> = candidates
        .iter()
        .map(|candidate| candidate.path.clone())
        .collect();

    let mut lightweight: HashMap<String, ExportFlags> = HashMap::new();
    for name in wanted {
        for (path, exports) in
            workspace.workspace_export_summaries(current_path, &name.to_lowercase())
        {
            let entry = lightweight.entry(path).or_default();
            for export in exports {
                if wanted.iter().any(|wanted| wanted == &export.name) {
                    entry.insert(export.name, (export.has_value, export.has_type));
                }
            }
        }
    }
    for (path, exports) in lightweight {
        if path == current_path
            || seen_paths.contains(&path)
            || paths_under_stdlib(workspace, &path)
        {
            continue;
        }
        seen_paths.insert(path.clone());
        candidates.push(WorkspaceCandidate { path, exports });
    }
    candidates
}

fn paths_under_stdlib(workspace: &Workspace, path: &str) -> bool {
    workspace
        .stdlib_dir()
        .is_some_and(|dir| Path::new(path).starts_with(dir))
}

fn range_param(params: &Value) -> Option<Range> {
    let range = params.get("range")?;
    let start = Position::from_json(range.get("start")?)?;
    let end = Position::from_json(range.get("end")?)?;
    Some(Range::new(start, end))
}

fn missing_from_diagnostic(
    diagnostic: &Diagnostic,
    source_text: &str,
    source_id: SourceId,
) -> Option<(String, Slot)> {
    let slot = match diagnostic.code.as_deref()? {
        "E2008" => Slot::Value,
        "E2009" => Slot::Type,
        _ => return None,
    };
    let span = primary_span(diagnostic, source_id)?;
    let name = source_text
        .get(span.start as usize..span.end as usize)?
        .trim();
    if !is_valid_identifier(name) {
        return None;
    }
    let before = source_text.get(..span.start as usize)?.trim_end();
    // Member access (`obj.missing`) and annotation names (`@missing`) cannot
    // be fixed by inserting a module import.
    if before.ends_with('.') || before.ends_with('@') {
        return None;
    }
    Some((name.to_string(), slot))
}

fn primary_span(diagnostic: &Diagnostic, source_id: SourceId) -> Option<Span> {
    if let Some(label) = diagnostic
        .labels
        .iter()
        .find(|label| label.is_primary && label.span.source == source_id)
    {
        return Some(label.span);
    }
    diagnostic
        .labels
        .iter()
        .find(|label| label.span.source == source_id)
        .map(|label| label.span)
}

fn overlaps(start: u32, end: u32, query_start: u32, query_end: u32) -> bool {
    if query_start == query_end {
        return start <= query_start && query_start <= end;
    }
    start < query_end && query_start < end
}

pub(crate) fn stdlib_exports() -> &'static HashMap<String, Vec<StdCandidate>> {
    static CACHE: OnceLock<HashMap<String, Vec<StdCandidate>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut map: HashMap<String, Vec<StdCandidate>> = HashMap::new();
        for &specifier in tsp_sema::stdlib::all_std_specifiers() {
            let Some((_, source)) = tsp_sema::stdlib::std_source(specifier) else {
                continue;
            };
            let model = SemanticModel::analyze_file(specifier, source);
            let entry = model.modules().entry;
            let Some(exports) = model.symbols().module_exports(entry) else {
                continue;
            };
            for (name, target) in &exports.named {
                let value = target.value.is_some();
                let ty = target.ty.is_some();
                if !value && !ty {
                    continue;
                }
                map.entry(name.clone()).or_default().push(StdCandidate {
                    specifier,
                    value,
                    ty,
                });
            }
        }
        map
    })
}

pub(crate) fn relative_specifier(from_file: &str, to_file: &str) -> Option<String> {
    let from_dir = Path::new(from_file).parent()?;
    let to_stripped = strip_module_extension(to_file);
    let to_path = Path::new(&to_stripped);
    let from_parts: Vec<Component<'_>> = from_dir.components().collect();
    let to_parts: Vec<Component<'_>> = to_path.components().collect();
    if to_parts.is_empty() {
        return None;
    }
    let mut common = 0;
    while common < from_parts.len()
        && common + 1 < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from_parts.len() {
        parts.push("..".to_string());
    }
    if parts.is_empty() {
        parts.push(".".to_string());
    }
    for part in &to_parts[common..] {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    let joined = parts.join("/");
    if joined.starts_with('.') {
        Some(joined)
    } else {
        Some(format!("./{joined}"))
    }
}

fn strip_module_extension(path: &str) -> String {
    if let Some(stripped) = path.strip_suffix(".d.tsp") {
        return stripped.to_string();
    }
    if let Some(stripped) = path.strip_suffix(".tsp") {
        return stripped.to_string();
    }
    path.to_string()
}

pub(crate) fn build_import_edit(
    items: &[ModuleItem],
    text: &str,
    line_index: &LineIndex,
    name: &str,
    specifier: &str,
    slot: Slot,
) -> Option<(Range, String)> {
    if let Some(declaration) = find_named_import(items, specifier, slot) {
        let clause = declaration.clause.as_ref()?;
        let named = clause.named.as_ref()?;
        let already_bound = named.iter().any(|specifier| {
            let local = specifier
                .alias
                .as_ref()
                .map_or(specifier.name.name.as_str(), |alias| alias.name.as_str());
            local == name && fits_slot(specifier.is_type_only, slot)
        });
        if already_bound {
            return None;
        }
        let close = find_closing_brace(text, clause.span)?;
        let mut insert = close;
        while insert > clause.span.start as usize {
            let Some(previous) = text[..insert].chars().next_back() else {
                break;
            };
            if previous.is_whitespace() {
                insert -= previous.len_utf8();
            } else {
                break;
            }
        }
        let new_text = if named.is_empty() {
            name.to_string()
        } else {
            format!(", {name}")
        };
        let range = line_index.range(text, insert as u32, insert as u32);
        return Some((range, new_text));
    }
    let last_import_end = items.iter().rev().find_map(|item| match item {
        ModuleItem::Import(declaration) => Some(declaration.span.end),
        _ => None,
    });
    let (insert, prefix) = match last_import_end {
        Some(end) => {
            let bytes = text.as_bytes();
            let mut position = (end as usize).min(bytes.len());
            if bytes.get(position) == Some(&b';') {
                position += 1;
            }
            while matches!(bytes.get(position), Some(b' ' | b'\t' | b'\r')) {
                position += 1;
            }
            if bytes.get(position) == Some(&b'\n') {
                position += 1;
                (position, "")
            } else if position > 0 && bytes.get(position - 1) != Some(&b'\n') {
                (position, "\n")
            } else {
                (position, "")
            }
        }
        None => (0, ""),
    };
    let import_keyword = match slot {
        Slot::Value => "import",
        Slot::Type => "import type",
    };
    let new_text = format!("{prefix}{import_keyword} {{ {name} }} from \"{specifier}\"\n");
    let range = line_index.range(text, insert as u32, insert as u32);
    Some((range, new_text))
}

fn find_named_import<'a>(
    items: &'a [ModuleItem],
    specifier: &str,
    slot: Slot,
) -> Option<&'a ImportDeclaration> {
    items.iter().find_map(|item| match item {
        ModuleItem::Import(declaration) => {
            let source_matches = declaration
                .source
                .trim_matches(|ch| ch == '"' || ch == '\'')
                == specifier;
            let has_named = declaration
                .clause
                .as_ref()
                .and_then(|clause| clause.named.as_ref())
                .is_some();
            if source_matches && has_named && fits_slot(declaration.is_type_only, slot) {
                Some(declaration)
            } else {
                None
            }
        }
        _ => None,
    })
}

fn fits_slot(is_type_only: bool, slot: Slot) -> bool {
    !is_type_only || slot == Slot::Type
}

fn find_closing_brace(text: &str, clause: Span) -> Option<usize> {
    let slice = text.get(clause.start as usize..clause.end as usize)?;
    slice.rfind('}').map(|index| clause.start as usize + index)
}
