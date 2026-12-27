//! Position-based symbol and type queries for [`super::SemanticModel`].
//!
//! Inputs are a source file and byte offset. Queries are answered from a lazy
//! per-source index built once on first use: spans are sorted by
//! `(start, length)` with a prefix maximum of span ends, so containment
//! lookups run in `O(log N + k)` instead of scanning every symbol, reference,
//! and AST node on each query. The winning span is always the strictly
//! narrowest containing span, matching the original linear scan.

use std::collections::HashMap;
use std::sync::Arc;

use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{Expr, ExprKind, Pattern, PatternKind, TypeKind, TypeNode, TypeQuery};

use crate::symbol::SymbolId;
use crate::ty::TypeId;
use crate::{NameAnalysis, TypeCheckResult};

use super::walk::{self, AstVisitor};
use super::SemanticModel;

impl SemanticModel {
    /// Finds the innermost symbol referenced or declared at a byte `offset`.
    pub fn symbol_at(&self, source: SourceId, offset: u32) -> Option<SymbolId> {
        self.source_index(source).symbol_at(offset)
    }

    /// Finds the innermost expression type or symbol type at a byte `offset`.
    pub fn type_at(&self, source: SourceId, offset: u32) -> Option<TypeId> {
        let index = self.source_index(source);
        if let Some(ty) = index.type_at(offset) {
            return Some(ty);
        }
        let symbol = index.symbol_at(offset)?;
        self.type_of_symbol(symbol)
    }

    /// Returns the exact inferred expression type at `span` in `module`.
    ///
    /// Unlike [`Self::type_at`], this never selects a nested expression that
    /// happens to share the span's start offset, and never substitutes a
    /// declaration's symbol type for an expression query.
    pub fn type_of_expr_span(&self, module: crate::ModuleId, span: Span) -> Option<TypeId> {
        let module = self.analysis.modules.modules.get(module.0 as usize)?;
        if module.source_id != span.source {
            return None;
        }
        self.source_index(span.source)
            .expr_types
            .get(&span)
            .copied()
    }

    /// Returns the semantic type lowered for the authored type node at `span`.
    ///
    /// This is exact-span provenance: synthetic nodes and spans belonging to a
    /// different module are intentionally unresolved.
    pub fn type_of_type_span(&self, module: crate::ModuleId, span: Span) -> Option<TypeId> {
        let module = self.analysis.modules.modules.get(module.0 as usize)?;
        if module.source_id != span.source {
            return None;
        }
        self.world.type_nodes.get(&span).copied()
    }

    /// Returns the symbol mapped to an exact declaration or reference span.
    pub fn symbol_at_exact_span(&self, span: Span) -> Option<SymbolId> {
        self.source_index(span.source)
            .exact_symbols
            .get(&span)
            .copied()
    }

    /// Returns the cached index for `source`, building it on first use.
    fn source_index(&self, source: SourceId) -> Arc<SourceQueryIndex> {
        let mut cache = self
            .query_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = cache.get(&source) {
            return Arc::clone(index);
        }
        let index = Arc::new(SourceQueryIndex::build(
            &self.analysis,
            &self.checked,
            source,
        ));
        cache.insert(source, Arc::clone(&index));
        index
    }
}

/// One span-backed value in a [`SpanIndex`].
struct SpanEntry<T> {
    start: u32,
    end: u32,
    /// Collection order, used to break equal-length ties like the original scan.
    priority: u32,
    value: T,
}

impl<T> SpanEntry<T> {
    fn new(span: Span, priority: u32, value: T) -> Self {
        Self {
            start: span.start,
            end: span.end,
            priority,
            value,
        }
    }
}

/// Sorted span table with a prefix maximum of effective ends.
struct SpanIndex<T> {
    entries: Vec<SpanEntry<T>>,
    max_end: Vec<u32>,
}

impl<T: Copy> SpanIndex<T> {
    fn new(mut entries: Vec<SpanEntry<T>>) -> Self {
        entries.sort_by_key(|entry| (entry.start, entry.end - entry.start));
        let mut max_end = Vec::with_capacity(entries.len());
        let mut running = 0u32;
        for entry in &entries {
            running = running.max(effective_end(entry.start, entry.end));
            max_end.push(running);
        }
        Self { entries, max_end }
    }

    /// Returns the narrowest span containing `offset`.
    fn lookup(&self, offset: u32) -> Option<T> {
        let limit = self.entries.partition_point(|entry| entry.start <= offset);
        let mut best: Option<(u32, u32, T)> = None;
        let mut index = limit;
        while index > 0 {
            index -= 1;
            if self.max_end[index] <= offset {
                break;
            }
            let entry = &self.entries[index];
            if !span_contains(entry.start, entry.end, offset) {
                continue;
            }
            let candidate = (entry.end - entry.start, entry.priority, entry.value);
            match best {
                Some((best_len, best_priority, _))
                    if (best_len, best_priority) <= (candidate.0, candidate.1) => {}
                _ => best = Some(candidate),
            }
        }
        best.map(|(_, _, value)| value)
    }
}

/// Per-source symbol and expression-type indexes.
pub(super) struct SourceQueryIndex {
    symbols: SpanIndex<SymbolId>,
    types: SpanIndex<TypeId>,
    exact_symbols: HashMap<Span, SymbolId>,
    expr_types: HashMap<Span, TypeId>,
}

impl SourceQueryIndex {
    fn build(analysis: &NameAnalysis, checked: &TypeCheckResult, source: SourceId) -> Self {
        let mut symbol_entries = Vec::new();
        let mut exact_symbols = HashMap::new();
        let mut symbol_priority = 0u32;
        for symbol in analysis.symbols.iter_symbols() {
            if symbol.decl_span.source == source {
                symbol_entries.push(SpanEntry::new(symbol.decl_span, symbol_priority, symbol.id));
                exact_symbols.entry(symbol.decl_span).or_insert(symbol.id);
                symbol_priority += 1;
            }
        }
        for (&span, &symbol) in &analysis.span_refs {
            if span.source == source {
                symbol_entries.push(SpanEntry::new(span, symbol_priority, symbol));
                exact_symbols.entry(span).or_insert(symbol);
                symbol_priority += 1;
            }
        }

        let mut type_entries = Vec::new();
        let mut expr_types = HashMap::new();
        let mut type_priority = 0u32;
        if let Some(module) = analysis
            .modules
            .iter()
            .find(|module| module.source_id == source)
        {
            let mut visitor = IndexVisitor {
                analysis,
                checked,
                module: module.id,
                source,
                symbol_entries: &mut symbol_entries,
                symbol_priority: &mut symbol_priority,
                exact_symbols: &mut exact_symbols,
                type_entries: &mut type_entries,
                expr_types: &mut expr_types,
                type_priority: &mut type_priority,
            };
            walk::walk_source_file(&mut visitor, &module.ast);
        }

        Self {
            symbols: SpanIndex::new(symbol_entries),
            types: SpanIndex::new(type_entries),
            exact_symbols,
            expr_types,
        }
    }

    fn symbol_at(&self, offset: u32) -> Option<SymbolId> {
        self.symbols.lookup(offset)
    }

    fn type_at(&self, offset: u32) -> Option<TypeId> {
        self.types.lookup(offset)
    }
}

/// `end` adjusted so empty spans still match exactly at their start offset.
fn effective_end(start: u32, end: u32) -> u32 {
    if end > start {
        end
    } else {
        start.saturating_add(1)
    }
}

fn span_contains(start: u32, end: u32, offset: u32) -> bool {
    if end == start {
        offset == start
    } else {
        start <= offset && offset < end
    }
}

struct IndexVisitor<'a> {
    analysis: &'a NameAnalysis,
    checked: &'a TypeCheckResult,
    module: crate::ModuleId,
    source: SourceId,
    symbol_entries: &'a mut Vec<SpanEntry<SymbolId>>,
    symbol_priority: &'a mut u32,
    exact_symbols: &'a mut HashMap<Span, SymbolId>,
    type_entries: &'a mut Vec<SpanEntry<TypeId>>,
    expr_types: &'a mut HashMap<Span, TypeId>,
    type_priority: &'a mut u32,
}

impl IndexVisitor<'_> {
    fn consider_symbol(&mut self, span: Span, symbol: SymbolId) {
        if span.source != self.source {
            return;
        }
        self.exact_symbols.entry(span).or_insert(symbol);
        self.symbol_entries
            .push(SpanEntry::new(span, *self.symbol_priority, symbol));
        *self.symbol_priority += 1;
    }

    fn consider_type(&mut self, span: Span, ty: TypeId) {
        if span.source != self.source {
            return;
        }
        self.type_entries
            .push(SpanEntry::new(span, *self.type_priority, ty));
        *self.type_priority += 1;
    }
}

impl AstVisitor for IndexVisitor<'_> {
    fn expr(&mut self, expr: &Expr) {
        if let Some(&ty) = self.checked.expr_types.get(&(self.module, expr.id)) {
            self.expr_types.entry(expr.span).or_insert(ty);
            self.consider_type(expr.span, ty);
        }
        match &expr.kind {
            ExprKind::Ident(ident) => {
                if let Some(&symbol) = self.analysis.value_refs.get(&(self.module, expr.id)) {
                    self.consider_symbol(ident.span, symbol);
                }
            }
            ExprKind::Member { property, .. } => {
                if let Some(&symbol) = self.analysis.value_refs.get(&(self.module, expr.id)) {
                    self.consider_symbol(property.span, symbol);
                }
            }
            _ => {}
        }
    }

    fn ty(&mut self, ty: &TypeNode) {
        let span = match &ty.kind {
            TypeKind::Reference(reference) => reference.name.span,
            TypeKind::Infer { name, .. } => name.span,
            TypeKind::TypeQuery(TypeQuery::QualifiedName(name)) => name.span,
            _ => return,
        };
        let symbol = self
            .analysis
            .type_refs
            .get(&(self.module, ty.id))
            .or_else(|| self.analysis.value_refs.get(&(self.module, ty.id)))
            .copied();
        if let Some(symbol) = symbol {
            self.consider_symbol(span, symbol);
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        let span = match &pattern.kind {
            PatternKind::Enum { path, .. } => {
                path.parts.last().map(|part| part.span).unwrap_or(path.span)
            }
            PatternKind::Ident { name, .. } | PatternKind::Type { name, .. } => name.span,
            _ => return,
        };
        if let Some(&symbol) = self.analysis.value_refs.get(&(self.module, pattern.id)) {
            self.consider_symbol(span, symbol);
        }
    }
}
