//! Position-based symbol and type queries for [`super::SemanticModel`].
//!
//! Inputs are a source file and byte offset. The walker finds the smallest
//! containing declaration or reference span for [`SemanticModel::symbol_at`],
//! and the smallest typed expression span, falling back to the symbol type,
//! for [`SemanticModel::type_at`].

use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{Expr, Pattern, PatternKind, TypeKind, TypeNode, TypeQuery};

use crate::symbol::SymbolId;
use crate::ty::TypeId;
use crate::{NameAnalysis, TypeCheckResult};

use super::walk::{self, AstVisitor};
use super::SemanticModel;

impl SemanticModel {
    /// Finds the innermost symbol referenced or declared at a byte `offset`.
    pub fn symbol_at(&self, source: SourceId, offset: u32) -> Option<SymbolId> {
        let mut best: Option<(u32, SymbolId)> = None;
        for symbol in self.analysis.symbols.iter_symbols() {
            let span = symbol.decl_span;
            if span.source != source || !span_contains(span, offset) {
                continue;
            }
            consider_span(&mut best, span, symbol.id);
        }
        for (&span, &symbol) in &self.analysis.span_refs {
            if span.source != source || !span_contains(span, offset) {
                continue;
            }
            consider_span(&mut best, span, symbol);
        }
        let mut visitor = SymbolVisitor {
            analysis: &self.analysis,
            source,
            offset,
            best,
        };
        if let Some(module) = self
            .analysis
            .modules
            .iter()
            .find(|module| module.source_id == source)
        {
            walk::walk_source_file(&mut visitor, &module.ast);
        }
        visitor.best.map(|(_, symbol)| symbol)
    }

    /// Finds the innermost expression type or symbol type at a byte `offset`.
    pub fn type_at(&self, source: SourceId, offset: u32) -> Option<TypeId> {
        let mut visitor = TypeVisitor {
            checked: &self.checked,
            source,
            offset,
            best: None,
        };
        if let Some(module) = self
            .analysis
            .modules
            .iter()
            .find(|module| module.source_id == source)
        {
            walk::walk_source_file(&mut visitor, &module.ast);
        }
        if let Some((_, ty)) = visitor.best {
            return Some(ty);
        }
        let symbol = self.symbol_at(source, offset)?;
        self.type_of_symbol(symbol)
    }
}

fn span_contains(span: Span, offset: u32) -> bool {
    if span.is_empty() {
        return offset == span.start;
    }
    span.start <= offset && offset < span.end
}

fn consider_span(best: &mut Option<(u32, SymbolId)>, span: Span, symbol: SymbolId) {
    let len = span.len();
    match best {
        Some((best_len, _)) if *best_len <= len => {}
        _ => *best = Some((len, symbol)),
    }
}

struct SymbolVisitor<'a> {
    analysis: &'a NameAnalysis,
    source: SourceId,
    offset: u32,
    best: Option<(u32, SymbolId)>,
}

impl SymbolVisitor<'_> {
    fn consider(&mut self, span: Span, symbol: SymbolId) {
        if span.source != self.source || !span_contains(span, self.offset) {
            return;
        }
        consider_span(&mut self.best, span, symbol);
    }
}

impl AstVisitor for SymbolVisitor<'_> {
    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            tsp_syntax::ast::ExprKind::Ident(ident) => {
                if let Some(&symbol) = self.analysis.value_refs.get(&expr.id) {
                    self.consider(ident.span, symbol);
                }
            }
            tsp_syntax::ast::ExprKind::Member { property, .. } => {
                if let Some(&symbol) = self.analysis.value_refs.get(&expr.id) {
                    self.consider(property.span, symbol);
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
            .get(&ty.id)
            .or_else(|| self.analysis.value_refs.get(&ty.id))
            .copied();
        if let Some(symbol) = symbol {
            self.consider(span, symbol);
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
        if let Some(&symbol) = self.analysis.value_refs.get(&pattern.id) {
            self.consider(span, symbol);
        }
    }
}

struct TypeVisitor<'a> {
    checked: &'a TypeCheckResult,
    source: SourceId,
    offset: u32,
    best: Option<(u32, TypeId)>,
}

impl AstVisitor for TypeVisitor<'_> {
    fn expr(&mut self, expr: &Expr) {
        let span = expr.span;
        if span.source != self.source || !span_contains(span, self.offset) {
            return;
        }
        let Some(&ty) = self.checked.expr_types.get(&expr.id) else {
            return;
        };
        let len = span.len();
        match self.best {
            Some((best_len, _)) if best_len <= len => {}
            _ => self.best = Some((len, ty)),
        }
    }
}
