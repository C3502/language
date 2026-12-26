//! `textDocument/hover` backed by the semantic model and syntax indexes.
//!
//! Hover output follows the TypeScript language server style: a `tsp` code
//! block containing the declaration signature, optionally followed by a
//! `---` separator and the declaration's rendered JSDoc comment.

use std::sync::Arc;

use serde_json::{json, Value};
use tsp_diagnostics::{SourceId, Span};
use tsp_ir::ExpandedModel;
use tsp_sema::{ModuleId, SemanticModel};

use crate::handlers::ast_index::{ModuleIndex, ModuleIndexCache};
use crate::handlers::members::{self, ResolvedDecl};
use crate::handlers::{jsdoc, macro_symbols};
use crate::handlers::{position_param, uri_param};
use crate::position::{LineIndex, Range};
use crate::workspace::Workspace;

/// Handles `textDocument/hover`.
pub fn hover(workspace: &mut Workspace, params: &Value) -> Value {
    let Some(uri) = uri_param(params) else {
        return Value::Null;
    };
    let Some(position) = position_param(params) else {
        return Value::Null;
    };
    let Some(path) = workspace.path(uri).map(str::to_string) else {
        return Value::Null;
    };
    let text = workspace.text_arc(uri).unwrap_or_else(|| Arc::from(""));
    let line_index = workspace
        .line_index_arc(uri)
        .unwrap_or_else(|| Arc::new(LineIndex::new(&text)));
    let offset = line_index.offset(&text, position);
    let cache = workspace.index_cache(uri);

    let (resolved, fallback_target) = {
        let Some((model, expanded)) = workspace.analysis_with_expanded(uri) else {
            return Value::Null;
        };
        let fallback_target = model
            .modules()
            .iter()
            .find(|module| module.path == path)
            .and_then(|module| {
                crate::handlers::navigation::inactive_target_at(&module.inactive_regions, offset)
            });
        let resolved = hover_in_model(model, expanded, &path, &text, &line_index, offset, &cache);
        (resolved, fallback_target)
    };
    let resolved = resolved.or_else(|| {
        let target = fallback_target?;
        let model = workspace.analysis_for_target(uri, target)?;
        hover_in_model(model, None, &path, &text, &line_index, offset, &cache)
    });
    let Some((markdown, range)) = resolved else {
        return Value::Null;
    };

    json!({
        "contents": {
            "kind": "markdown",
            "value": markdown,
        },
        "range": range.to_json(),
    })
}

/// Resolves hover information under `offset` using one semantic model.
fn hover_in_model(
    model: &SemanticModel,
    expanded: Option<&ExpandedModel>,
    path: &str,
    text: &str,
    line_index: &LineIndex,
    offset: u32,
    cache: &ModuleIndexCache,
) -> Option<(String, Range)> {
    let module = model.modules().iter().find(|module| module.path == path)?;
    let index = cache.get(module.source_id, &module.ast);
    let context = HoverContext {
        model,
        expanded,
        cache,
        index: &index,
        line_index,
        module_id: module.id,
        source_id: module.source_id,
        path,
        text,
    };
    context.hover_at(offset)
}

/// Borrowed state shared by every hover-resolution branch.
struct HoverContext<'a, 'c> {
    model: &'a SemanticModel,
    expanded: Option<&'a ExpandedModel>,
    cache: &'c ModuleIndexCache,
    index: &'c ModuleIndex<'a>,
    line_index: &'c LineIndex,
    module_id: ModuleId,
    source_id: SourceId,
    path: &'a str,
    text: &'a str,
}

impl HoverContext<'_, '_> {
    fn hover_at(&self, offset: u32) -> Option<(String, Range)> {
        let model = self.model;
        let expanded = self.expanded;
        let index = self.index;
        let line_index = self.line_index;
        let module_id = self.module_id;
        let source_id = self.source_id;
        let path = self.path;
        let text = self.text;
        if let Some((specifier, span)) = index.module_specifier_at(offset) {
            let markdown = module_hover(model, module_id, specifier);
            let range = line_index.span_range(text, span);
            return Some((markdown, range));
        }

        if let Some(span) = index.this_span_at(offset) {
            let owner = index.enclosing_owner_at(offset)?;
            let target =
                members::resolve_declaration_at(model, index, source_id, owner.name_span.start)?;
            let markdown = format!(
                "`this: {}`\n\n{}",
                owner.name(),
                render_target(model, &target)
            );
            let range = line_index.span_range(text, span);
            return Some((markdown, range));
        }

        if let Some(span) = index.super_span_at(offset) {
            let owner = index.enclosing_owner_at(offset)?;
            let extends = owner.extends_span()?;
            let symbol = model.symbol_at(source_id, extends.start)?;
            let target = members::resolve_symbol_cached(model, self.cache, symbol, None)?;
            let markdown = render_target(model, &target);
            let range = line_index.span_range(text, span);
            return Some((markdown, range));
        }

        if let Some(annotation) = macro_symbols::annotation_at(text, source_id, offset) {
            if let Some(symbol) =
                macro_symbols::annotation_symbol(model, module_id, annotation.name)
            {
                if let Some(target) =
                    members::resolve_symbol_cached(model, self.cache, symbol, None)
                {
                    let markdown = render_target(model, &target);
                    let range = line_index.span_range(text, annotation.full_span);
                    return Some((markdown, range));
                }
            }
        }

        if let Some(target) =
            members::resolve_member_cached(model, self.cache, index, module_id, offset)
        {
            let markdown = render_target(model, &target);
            return Some((markdown, word_range(line_index, text, offset)));
        }

        if let Some(target) = members::resolve_declaration_at(model, index, source_id, offset) {
            let markdown = render_target(model, &target);
            return Some((markdown, word_range(line_index, text, offset)));
        }

        if let Some(symbol) = members::symbol_at_checked(model, index, source_id, text, offset) {
            if let Some(target) = members::resolve_symbol_cached(model, self.cache, symbol, None) {
                let markdown = render_use_site_target(model, symbol, &target, source_id, offset);
                return Some((markdown, word_range(line_index, text, offset)));
            }
        }

        if let Some(site) = index.import_specifier_at(offset) {
            let specifier = unquote(site.source);
            if let Some(target) = members::resolve_import_binding_cached(
                model,
                self.cache,
                module_id,
                specifier,
                &site.specifier.name.name,
            ) {
                let markdown = render_target(model, &target);
                return Some((markdown, word_range(line_index, text, offset)));
            }
        }

        if let Some(expanded) = expanded {
            let word = members::cursor_word(text, offset);
            if !word.is_empty() {
                if let Some(symbol) = macro_symbols::expanded_symbol_by_name(expanded, path, word) {
                    if let Some(target) = members::resolve_symbol(&expanded.model, symbol, None) {
                        let hover = jsdoc::render_hover(&target.signature, None);
                        let markdown = format!("{hover}\n\n*(Generated by compile-time macro)*");
                        return Some((markdown, word_range(line_index, text, offset)));
                    }
                }
            }
        }

        // Unresolved identifiers should not inherit a type from a colliding
        // syntax node; only non-identifier positions fall back to expression types.
        if !members::cursor_word(text, offset).is_empty() {
            return None;
        }
        let ty = model.type_at(source_id, offset)?;
        Some((
            jsdoc::render_hover(&model.display_type(ty), None),
            word_range(line_index, text, offset),
        ))
    }
}

fn module_hover(model: &SemanticModel, module_id: ModuleId, specifier: &str) -> String {
    let signature = format!("module {specifier}");
    let doc = model
        .modules()
        .resolve_specifier(module_id, unquote(specifier))
        .and_then(|target| model.modules().module(target).source_id.into())
        .and_then(|source_id| model.sources().try_get(source_id))
        .and_then(|source| jsdoc::extract_module(source.text()));
    jsdoc::render_hover(&signature, doc.as_ref())
}

fn render_target(model: &SemanticModel, target: &ResolvedDecl) -> String {
    let doc = model
        .sources()
        .try_get(target.source_id)
        .and_then(|source| jsdoc::extract(source.text(), target.full_span.start));
    jsdoc::render_hover(&target.signature, doc.as_ref())
}

/// Renders a use-site hover using the flow-narrowed expression type when it
/// is more specific than the declared binding type. Declaration-site hovers
/// continue to use [`render_target`] and therefore show the declared type.
fn render_use_site_target(
    model: &SemanticModel,
    symbol: tsp_sema::SymbolId,
    target: &ResolvedDecl,
    source_id: SourceId,
    offset: u32,
) -> String {
    let kind = model.symbols().symbol(symbol).kind;
    let is_binding = matches!(
        kind,
        tsp_sema::SymbolKind::Variable(_) | tsp_sema::SymbolKind::Parameter
    );
    if is_binding {
        if let (Some(declared), Some(narrowed)) = (
            model.type_of_symbol(symbol),
            model.type_at(source_id, offset),
        ) {
            if declared != narrowed {
                let declared_text = model.display_type(declared);
                let narrowed_text = model.display_type(narrowed);
                if target.signature.contains(&declared_text) {
                    let signature = target.signature.replacen(&declared_text, &narrowed_text, 1);
                    return render_signature(model, target, &signature);
                }
            }
        }
    }
    render_target(model, target)
}

fn render_signature(model: &SemanticModel, target: &ResolvedDecl, signature: &str) -> String {
    let doc = model
        .sources()
        .try_get(target.source_id)
        .and_then(|source| jsdoc::extract(source.text(), target.full_span.start));
    jsdoc::render_hover(signature, doc.as_ref())
}

fn unquote(source: &str) -> &str {
    source.trim_matches(|ch| ch == '"' || ch == '\'')
}

fn word_range(line_index: &LineIndex, text: &str, offset: u32) -> Range {
    let bytes = text.as_bytes();
    let mut start = (offset as usize).min(bytes.len());
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = (offset as usize).min(bytes.len());
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    while start < bytes.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    line_index.range(text, start as u32, end as u32)
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}

/// Returns a span covering `word_span` in the current document.
pub fn span_range(text: &str, span: Span) -> Range {
    LineIndex::new(text).span_range(text, span)
}
