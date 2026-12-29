//! One coordinate bridge for editor queries. Authored text owns every LSP
//! range. Semantic IDs never leave the snapshot that allocated them.

mod quote;
mod receiver;

use std::ops::Range as ByteRange;
use std::sync::{Arc, OnceLock};

use tsp_diagnostics::Span;
use tsp_macro::expand::ExpansionQuoteMapping;
use tsp_macro::{ExpandedModel, ExpansionSpanMapping};
use tsp_sema::{LoadedModule, SemanticModel, SymbolId};
use tsp_syntax::ast::QuotePart;

use crate::handlers::ast_index::{ModuleIndexCache, OwnedModuleIndex};
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, word_bytes, ResolvedMemberTarget};
use crate::position::{LineIndex, Position, Range};
use crate::workspace::Workspace;

pub(crate) use quote::QuotePreview;

pub(crate) struct EditorModels<'a> {
    pub raw: &'a SemanticModel,
    pub expanded: Option<&'a ExpandedModel>,
    pub quote_preview: Option<&'a OnceLock<Option<QuotePreview>>>,
}

impl<'a> EditorModels<'a> {
    pub fn raw_only(raw: &'a SemanticModel) -> Self {
        Self {
            raw,
            expanded: None,
            quote_preview: None,
        }
    }
}

/// The URI's actual open buffer, independent of any semantic snapshot.
pub(crate) struct QueryDocument {
    pub path: String,
    pub text: Arc<str>,
    pub lines: Arc<LineIndex>,
    pub cache: Arc<ModuleIndexCache>,
}

impl QueryDocument {
    pub fn open(workspace: &mut Workspace, uri: &str) -> Option<Self> {
        Some(Self {
            path: workspace.path(uri)?.to_owned(),
            text: workspace.text_arc(uri)?,
            lines: workspace.line_index_arc(uri)?,
            cache: workspace.index_cache(uri),
        })
    }

    pub fn offset(&self, position: Position) -> u32 {
        self.lines.offset(&self.text, position)
    }

    pub fn range(&self, bytes: ByteRange<u32>) -> Range {
        self.lines.range(&self.text, bytes.start, bytes.end)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Ordinary,
    MacroBody,
    Interpolation,
    QuotePreview,
    Expanded,
}

/// A semantic position with its own module, source text, and AST index.
struct Site<'a> {
    model: &'a SemanticModel,
    module: &'a LoadedModule,
    index: Arc<OwnedModuleIndex>,
    origin: Origin,
    offset: u32,
}

impl<'a> Site<'a> {
    fn new(
        model: &'a SemanticModel,
        module: &'a LoadedModule,
        cache: &ModuleIndexCache,
        origin: Origin,
        offset: u32,
    ) -> Self {
        Self {
            model,
            module,
            index: cache.get(module.source_id, &module.ast),
            origin,
            offset,
        }
    }

    fn text(&self) -> &'a str {
        self.model.sources().get(self.module.source_id).text()
    }

    fn entity(&self, cache: &ModuleIndexCache) -> Option<Entity<'a>> {
        let source_id = self.module.source_id;
        let wrap = |bytes: ByteRange<u32>| Span::new(source_id, bytes.start, bytes.end);
        let word = || wrap(word_bytes(self.text(), self.offset));
        let from_symbol = |symbol| members::resolve_symbol_target(self.model, cache, symbol, None);
        let (target, kind, span) = if let Some(span) = self.index.this_span_at(self.offset) {
            let owner = self.index.enclosing_owner_at(self.offset)?;
            (
                ResolvedMemberTarget {
                    source_id,
                    name_span: owner.name_span,
                },
                EntityKind::This,
                span,
            )
        } else if let Some(span) = self.index.super_span_at(self.offset) {
            let extends = self.index.enclosing_owner_at(self.offset)?.extends_span()?;
            let symbol = self.model.symbol_at(source_id, extends.start)?;
            (from_symbol(symbol)?, EntityKind::Reference(None), span)
        } else if let Some(target) = members::resolve_member_target(
            self.model,
            cache,
            &self.index,
            self.module.id,
            self.offset,
        ) {
            let span = self
                .index
                .member_at(self.offset)
                .map(|site| site.property.span);
            (
                target,
                EntityKind::Reference(None),
                span.unwrap_or_else(word),
            )
        } else if self.index.member_at(self.offset).is_some() {
            // Never let an unresolved property bind to an unrelated bare name.
            return None;
        } else if let Some(entry) = self.index.decl_at(self.offset) {
            (
                ResolvedMemberTarget {
                    source_id,
                    name_span: entry.name_span,
                },
                EntityKind::Declaration,
                entry.name_span,
            )
        } else if let Some((target, span)) = macro_symbols::annotation_at(
            self.text(),
            source_id,
            self.offset,
        )
        .and_then(|annotation| {
            let symbol =
                macro_symbols::annotation_symbol(self.model, self.module.id, annotation.name)?;
            Some((from_symbol(symbol)?, annotation.full_span))
        }) {
            (target, EntityKind::Reference(None), span)
        } else {
            let symbol = members::symbol_at_checked(
                self.model,
                &self.index,
                source_id,
                self.text(),
                self.offset,
            )
            .or_else(|| {
                let site = self.index.import_specifier_at(self.offset)?;
                members::import_binding_symbol(
                    self.model,
                    self.module.id,
                    unquote(site.source),
                    &site.specifier.name.name,
                )
            })?;
            (
                from_symbol(symbol)?,
                EntityKind::Reference(Some(symbol)),
                word(),
            )
        };
        Some(Entity {
            model: self.model,
            target,
            kind,
            use_span: span,
            offset: self.offset,
            origin: self.origin,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum EntityKind {
    Declaration,
    Reference(Option<SymbolId>),
    This,
}

pub(crate) struct Entity<'a> {
    pub model: &'a SemanticModel,
    pub target: ResolvedMemberTarget,
    pub kind: EntityKind,
    pub use_span: Span,
    pub offset: u32,
    origin: Origin,
}

pub(crate) struct DefinitionLocation {
    pub path: String,
    pub is_stdlib: bool,
    pub range: Range,
}

struct AuthoredSpan<'a> {
    path: &'a str,
    bytes: ByteRange<u32>,
    /// An invocation range is useful for navigation, but is not a token.
    exact: bool,
}

impl<'a> AuthoredSpan<'a> {
    fn exact(path: &'a str, bytes: ByteRange<u32>) -> Self {
        Self {
            path,
            bytes,
            exact: true,
        }
    }
}

/// A per-request view of the document and all of its semantic coordinate
/// spaces. Hover/definition and tokens use one declaration identity;
/// completion uses the same sites and receiver typing.
pub(crate) struct SemanticPosition<'a> {
    pub document: &'a QueryDocument,
    models: EditorModels<'a>,
    pub raw_module: &'a LoadedModule,
    pub raw_index: Arc<OwnedModuleIndex>,
    expanded_module: Option<&'a LoadedModule>,
    unchanged: Vec<&'a ExpansionSpanMapping>,
    quote_sites: Vec<(&'a LoadedModule, &'a ExpansionQuoteMapping)>,
}

impl<'a> SemanticPosition<'a> {
    pub fn new(document: &'a QueryDocument, models: EditorModels<'a>) -> Option<Self> {
        let raw_module = models.raw.modules().module_by_path(&document.path)?;
        let raw_index = document.cache.get(raw_module.source_id, &raw_module.ast);
        let mut expanded_module = None;
        let mut unchanged = Vec::new();
        let mut quote_sites = Vec::new();
        if let Some(expanded) = models.expanded {
            expanded_module = expanded
                .model
                .modules()
                .module_by_path(&document.path)
                .filter(|module| !Arc::ptr_eq(&module.ast, &raw_module.ast));
            unchanged.extend(
                expanded
                    .span_mappings_for(&document.path)
                    .iter()
                    .filter(|entry| entry.one_to_one),
            );
            unchanged.sort_by_key(|entry| entry.origin_end);
            for module in expanded
                .model
                .modules()
                .iter()
                .filter(|module| !module.is_stdlib)
            {
                for entry in expanded.quote_mappings_for(&module.path) {
                    if entry.origin_path == document.path {
                        quote_sites.push((module, entry));
                    }
                }
            }
            // A quote can run more than once, or in different modules. Use
            // the first viable exact site in a deterministic order.
            quote_sites.sort_by_key(|(module, entry)| (&module.path, entry.expanded_start));
        }
        Some(Self {
            document,
            models,
            raw_module,
            raw_index,
            expanded_module,
            unchanged,
            quote_sites,
        })
    }

    pub fn raw_model(&self) -> &'a SemanticModel {
        self.models.raw
    }

    fn expanded_module(&self) -> Option<(&'a SemanticModel, &'a LoadedModule)> {
        Some((&self.models.expanded?.model, self.expanded_module?))
    }

    pub fn resolve(&self, offset: u32) -> Option<Entity<'a>> {
        let word = word_bytes(&self.document.text, offset);
        self.query_sites(offset, &word, |site| {
            let entity = site.entity(&self.document.cache)?;
            if site.origin == Origin::QuotePreview {
                // Synthetic wrappers and splice placeholders have no authored
                // identity. Don't present them as definitions or hovers.
                self.map_span(&entity, entity.use_span)?;
                self.map_span(&entity, entity.target.name_span)?;
            }
            Some(entity)
        })
    }

    pub fn generated_symbols(
        &self,
    ) -> Option<(&'a SemanticModel, impl Iterator<Item = SymbolId> + '_)> {
        let (model, module) = self.expanded_module()?;
        let scope = model
            .symbols()
            .scope(*model.analysis().module_scopes.get(&module.id)?);
        let symbols = scope
            .value_bindings
            .values()
            .chain(scope.type_bindings.values())
            .copied()
            .filter(move |&id| {
                let symbol = model.symbols().symbol(id);
                symbol.module == module.id
                    && !is_synthetic_hygiene_name(&symbol.name)
                    && self
                        .expansion_span(&module.path, symbol.decl_span)
                        .is_some_and(|entry| !entry.one_to_one)
            });
        Some((model, symbols))
    }

    pub fn hover_range(&self, entity: &Entity<'_>) -> Option<Range> {
        let span = self.map_span(entity, entity.use_span)?;
        // Hover cannot express a range in another URI.
        (span.path == self.document.path).then(|| self.document.range(span.bytes))
    }

    pub fn has_authored_token(&self, entity: &Entity<'_>, token: Span) -> bool {
        self.map_span(entity, entity.use_span).is_some_and(|span| {
            span.exact
                && span.path == self.document.path
                && span.bytes.start <= token.start
                && token.end <= span.bytes.end
        })
    }

    fn query_sites<R>(
        &self,
        offset: u32,
        authored: &ByteRange<u32>,
        mut query: impl FnMut(Site<'a>) -> Option<R>,
    ) -> Option<R> {
        let cache = &self.document.cache;
        let quote_part = self.raw_index.quote_part_at(offset);
        if matches!(quote_part, Some(QuotePart::Raw(_))) {
            if let Some(expanded) = self.models.expanded {
                for &(module, entry) in &self.quote_sites {
                    if entry.origin_start <= authored.start
                        && authored.end <= entry.origin_end
                        && offset < entry.origin_end
                    {
                        let mapped = entry.expanded_start + (offset - entry.origin_start);
                        if let Some(value) = query(Site::new(
                            &expanded.model,
                            module,
                            cache,
                            Origin::Expanded,
                            mapped,
                        )) {
                            return Some(value);
                        }
                    }
                }
            }
            let preview = self
                .models
                .quote_preview?
                .get_or_init(|| QuotePreview::build(self.models.raw, &self.document.path, cache))
                .as_ref()?;
            let module = preview
                .model
                .modules()
                .module_by_path(&self.document.path)?;
            let offset = preview.payload_offset(offset, authored)?;
            return query(Site::new(
                &preview.model,
                module,
                cache,
                Origin::QuotePreview,
                offset,
            ));
        }
        let origin = if matches!(quote_part, Some(QuotePart::Interpolation(_))) {
            Origin::Interpolation
        } else if self.raw_index.in_macro_body(offset) {
            Origin::MacroBody
        } else {
            Origin::Ordinary
        };
        if origin == Origin::Ordinary {
            if let Some((model, module)) = self.expanded_module() {
                let index = self
                    .unchanged
                    .partition_point(|entry| entry.origin_end <= offset);
                if let Some(entry) = self.unchanged.get(index).filter(|entry| {
                    entry.origin_start <= authored.start && authored.end <= entry.origin_end
                }) {
                    let mapped = entry.expanded_start + (offset - entry.origin_start);
                    if let Some(value) =
                        query(Site::new(model, module, cache, Origin::Expanded, mapped))
                    {
                        return Some(value);
                    }
                }
            }
        }
        query(Site {
            model: self.models.raw,
            module: self.raw_module,
            index: Arc::clone(&self.raw_index),
            origin,
            offset,
        })
    }

    pub(crate) fn in_raw_quote(&self, offset: u32) -> bool {
        matches!(
            self.raw_index.quote_part_at(offset),
            Some(QuotePart::Raw(_))
        )
    }

    pub fn generated(&self, entity: &Entity<'_>) -> bool {
        if entity.origin != Origin::Expanded {
            return false;
        }
        let source = entity.model.sources().get(entity.target.source_id);
        self.expansion_span(source.path(), entity.target.name_span)
            .is_some_and(|entry| !entry.one_to_one)
    }

    pub fn definition(&self, entity: &Entity<'_>) -> Option<DefinitionLocation> {
        let span = self.map_span(entity, entity.target.name_span)?;
        self.location(span.path, span.bytes)
    }

    fn map_span<'b>(&self, entity: &Entity<'b>, span: Span) -> Option<AuthoredSpan<'b>>
    where
        'a: 'b,
    {
        let path = entity.model.sources().try_get(span.source)?.path();
        Some(match entity.origin {
            Origin::Expanded => self.expanded_origin(path, span)?,
            Origin::QuotePreview => AuthoredSpan::exact(
                path,
                self.models
                    .quote_preview?
                    .get()?
                    .as_ref()?
                    .authored_range(path, span)?,
            ),
            _ => AuthoredSpan::exact(path, span.start..span.end),
        })
    }

    fn expanded_origin<'b>(&self, path: &'b str, span: Span) -> Option<AuthoredSpan<'b>>
    where
        'a: 'b,
    {
        let expanded = self.models.expanded?;
        let quotes = expanded.quote_mappings_for(path);
        let index = quotes.partition_point(|entry| entry.expanded_end <= span.start);
        if let Some(entry) = quotes
            .get(index)
            .filter(|entry| entry.expanded_start <= span.start && span.end <= entry.expanded_end)
        {
            let start = entry.origin_start + (span.start - entry.expanded_start);
            return Some(AuthoredSpan::exact(
                &entry.origin_path,
                start..start + span.len(),
            ));
        }
        if let Some(entry) = self.expansion_span(path, span) {
            if entry.one_to_one && span.end <= entry.expanded_end {
                let start = entry.origin_start + (span.start - entry.expanded_start);
                return Some(AuthoredSpan::exact(path, start..start + span.len()));
            }
            if !entry.one_to_one {
                // A synthesized spelling (including a name assembled by
                // splices) has no authored token. Use the entire invocation,
                // never a guessed position somewhere within it.
                return Some(AuthoredSpan {
                    path,
                    bytes: entry.origin_start..entry.origin_end,
                    exact: false,
                });
            }
            return None;
        }
        // Standard library text is not rewritten.
        expanded
            .model
            .modules()
            .module_by_path(path)
            .filter(|module| module.is_stdlib)
            .map(|_| AuthoredSpan::exact(path, span.start..span.end))
    }

    fn expansion_span(&self, path: &str, span: Span) -> Option<&'a ExpansionSpanMapping> {
        let spans = self.models.expanded?.span_mappings_for(path);
        let index = spans.partition_point(|entry| entry.expanded_end <= span.start);
        spans
            .get(index)
            .filter(|entry| entry.expanded_start <= span.start)
    }

    fn location(&self, path: &str, bytes: ByteRange<u32>) -> Option<DefinitionLocation> {
        let raw = self.models.raw;
        let (model, module) = raw
            .modules()
            .module_by_path(path)
            .map(|module| (raw, module))
            .or_else(|| {
                // An expansion may introduce imports from a library module that
                // wasn't reachable before expansion. Its text is still authored.
                let expanded = &self.models.expanded?.model;
                let module = expanded.modules().module_by_path(path)?;
                module.is_stdlib.then_some((expanded, module))
            })?;
        let source = model.sources().get(module.source_id);
        source
            .text()
            .get(bytes.start as usize..bytes.end as usize)?;
        let range = if path == self.document.path {
            self.document.range(bytes)
        } else {
            LineIndex::new(source.text()).range(source.text(), bytes.start, bytes.end)
        };
        Some(DefinitionLocation {
            path: path.to_owned(),
            is_stdlib: module.is_stdlib,
            range,
        })
    }
}

pub(super) fn unquote(text: &str) -> &str {
    text.trim_matches(['"', '\''])
}

pub(crate) fn is_synthetic_hygiene_name(name: &str) -> bool {
    name.starts_with("__tsp_hyg_") || name.starts_with("__tsp_macro_ref_")
}
