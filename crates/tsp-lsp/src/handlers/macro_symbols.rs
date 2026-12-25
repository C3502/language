//! Shared helpers for annotation/macro lookup and macro-expanded symbols.
//!
//! Semantic-token classification, hover, definition, completion, and
//! signature help all reason about `@name` decorators and about symbols
//! produced by compile-time macro expansion. This module centralizes those
//! lookups so every handler agrees on which macro/annotation a name refers
//! to and which expanded-model symbol fills in a name missing from the raw
//! model.

use std::collections::HashSet;

use tsp_diagnostics::{SourceId, Span};
use tsp_ir::ExpandedModel;
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};

use crate::handlers::members::is_word_byte;

/// One `@Name` annotation or macro invocation located in source text.
pub(crate) struct AnnotationRef<'a> {
    pub(crate) name: &'a str,
    pub(crate) name_span: Span,
    pub(crate) full_span: Span,
}

/// Finds the `@Name` invocation around `offset`, including when the cursor
/// sits on the leading `@`.
pub(crate) fn annotation_at(
    text: &str,
    source_id: SourceId,
    offset: u32,
) -> Option<AnnotationRef<'_>> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    let (name_start, name_end) = if bytes.get(cursor) == Some(&b'@') {
        let start = cursor + 1;
        let end = scan_ident(bytes, start);
        if end == start {
            return None;
        }
        (start, end)
    } else {
        let mut start = cursor;
        while start > 0 && is_word_byte(bytes[start - 1]) {
            start -= 1;
        }
        let mut end = cursor;
        while end < bytes.len() && is_word_byte(bytes[end]) {
            end += 1;
        }
        if start == end {
            return None;
        }
        (start, end)
    };
    let at = (0..name_start)
        .rev()
        .find(|&index| !bytes[index].is_ascii_whitespace())?;
    if bytes[at] != b'@' {
        return None;
    }
    if at > 0 && is_word_byte(bytes[at - 1]) {
        return None;
    }
    Some(AnnotationRef {
        name: &text[name_start..name_end],
        name_span: Span::new(source_id, name_start as u32, name_end as u32),
        full_span: Span::new(source_id, at as u32, name_end as u32),
    })
}

/// Returns the partial `@prefix` being typed before `offset`.
pub(crate) fn annotation_completion_prefix(text: &str, offset: u32) -> Option<&str> {
    let bytes = text.as_bytes();
    let cursor = (offset as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    while start < cursor && !text.is_char_boundary(start) {
        start += 1;
    }
    let mut before = start;
    while before > 0 && matches!(bytes[before - 1], b' ' | b'\t') {
        before -= 1;
    }
    if before > 0 && bytes[before - 1] == b'@' {
        Some(&text[start..cursor])
    } else {
        None
    }
}

/// Whether `kind` is a macro or annotation declaration.
pub(crate) fn is_annotation_kind(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Macro | SymbolKind::Annotation)
}

/// Resolves an annotation/macro name to its declaration symbol.
///
/// Symbols visible in `module` win; otherwise standard-library built-ins are
/// searched globally so target-filtered `@Platform` sites still resolve.
pub(crate) fn annotation_symbol(
    model: &SemanticModel,
    module: ModuleId,
    name: &str,
) -> Option<SymbolId> {
    for symbol_id in model.visible_symbols_in_module(module) {
        let symbol = model.symbols().symbol(symbol_id);
        if symbol.name == name && is_annotation_kind(symbol.kind) {
            return Some(symbol_id);
        }
    }
    let mut stdlib = None;
    for symbol in model.symbols().iter_symbols() {
        if symbol.name != name || !is_annotation_kind(symbol.kind) {
            continue;
        }
        if !model.modules().module(symbol.module).is_stdlib {
            return Some(symbol.id);
        }
        stdlib = Some(symbol.id);
    }
    stdlib
}

/// Collects every macro/annotation that should appear in `@` completion.
///
/// Local and imported symbols come first; built-ins such as `Platform`,
/// `Architecture`, and `Evaluation` are included even when they were not
/// explicitly imported.
pub(crate) fn visible_annotations(model: &SemanticModel, module: ModuleId) -> Vec<SymbolId> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for symbol_id in model.visible_symbols_in_module(module) {
        let symbol = model.symbols().symbol(symbol_id);
        if is_annotation_kind(symbol.kind) && seen.insert(symbol.name.clone()) {
            items.push(symbol_id);
        }
    }
    for symbol in model.symbols().iter_symbols() {
        if is_annotation_kind(symbol.kind) && seen.insert(symbol.name.clone()) {
            items.push(symbol.id);
        }
    }
    items
}

/// Finds a symbol by name in the expanded module whose path matches `path`.
pub(crate) fn expanded_symbol_by_name(
    expanded: &ExpandedModel,
    path: &str,
    name: &str,
) -> Option<SymbolId> {
    let module = expanded
        .model
        .modules()
        .iter()
        .find(|module| module.path == path)?;
    let scope = expanded
        .model
        .analysis()
        .module_scopes
        .get(&module.id)
        .copied()?;
    expanded
        .model
        .symbols()
        .lookup_value_in_scope(scope, name)
        .or_else(|| expanded.model.symbols().lookup_type_in_scope(scope, name))
}

/// Finds a standard-library symbol by name when the raw model has no binding
/// for a reference inside a target-filtered declaration.
pub(crate) fn stdlib_symbol(
    model: &SemanticModel,
    name: &str,
    accept: impl Fn(SymbolKind) -> bool,
) -> Option<SymbolId> {
    let mut found = None;
    for symbol in model.symbols().iter_symbols() {
        if symbol.name != name
            || !accept(symbol.kind)
            || !model.modules().module(symbol.module).is_stdlib
        {
            continue;
        }
        found = Some(symbol.id);
    }
    found
}

fn scan_ident(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    end
}
