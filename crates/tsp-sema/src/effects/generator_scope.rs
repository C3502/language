//! Scoped escape checking for generators that perform handled effect
//! operations.
//!
//! Calling such a generator installs a suspended execution that still owes an
//! effect handled by the enclosing `try ... catch (Eff.op(...), resume)`. The
//! generator value is therefore confined to that handler's `try` body: it may
//! be advanced there, but returning, storing, aliasing, capturing, or passing
//! it out would resume work after the handler has gone away.

use std::collections::{BTreeSet, HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    ArrowBody, BlockStmt, CatchBinding, CatchClause, ClassMember, Declaration, Expr, ExprKind,
    ForOfStmt, ForTarget, FunctionDeclaration, Statement, StmtKind,
};
use tsp_syntax::visit::{walk_expr, walk_statement, Visitor};

use super::{CapabilityKey, EffectsResult};
use crate::check::{ResolvedCall, TypeCheckResult};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::NameAnalysis;

pub(super) fn check(
    analysis: &NameAnalysis,
    checked: &TypeCheckResult,
    effects: &EffectsResult,
) -> DiagnosticBag {
    let mut diagnostics = DiagnosticBag::new();
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        let mut generators = HashSet::new();
        GeneratorCollector {
            analysis,
            out: &mut generators,
        }
        .visit_source_file(&module.ast);
        if generators.is_empty() {
            continue;
        }

        let mut regions = Vec::new();
        RegionCollector {
            checked,
            out: &mut regions,
        }
        .visit_source_file(&module.ast);
        if regions.is_empty() {
            continue;
        }

        let mut calls = HashSet::new();
        let mut bindings = HashMap::new();
        CallCollector {
            analysis,
            checked,
            effects,
            module: module.id,
            generators: &generators,
            regions: &regions,
            calls: &mut calls,
            bindings: &mut bindings,
        }
        .visit_source_file(&module.ast);
        if calls.is_empty() {
            continue;
        }

        let mut escapes = EscapeVisitor {
            analysis,
            module: module.id,
            calls: &calls,
            bindings: &bindings,
            closure_depth: 0,
            allow_direct: false,
            diagnostics: Vec::new(),
        };
        escapes.visit_source_file(&module.ast);
        for (span, declaration) in escapes.diagnostics {
            diagnostics.push(
                Diagnostic::error(
                    "an effectful generator cannot escape the `try`/`catch` block that handles its effect",
                )
                .with_code("E3087")
                .with_primary(span, "scoped effectful generator escapes here")
                .with_secondary(
                    declaration,
                    "the generator remains tied to this handler scope",
                ),
            );
        }
    }
    diagnostics
}

fn span_contains(outer: Span, inner: Span) -> bool {
    outer.source == inner.source && outer.start <= inner.start && inner.end <= outer.end
}

fn direct_call(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Paren(inner) => direct_call(inner),
        ExprKind::Call { .. } => Some(expr),
        _ => None,
    }
}

struct GeneratorCollector<'a> {
    analysis: &'a NameAnalysis,
    out: &'a mut HashSet<SymbolId>,
}

impl<'a> Visitor<'a> for GeneratorCollector<'a> {
    fn visit_declaration(&mut self, node: &'a Declaration) {
        if let Declaration::Function(FunctionDeclaration {
            is_generator: true,
            name: Some(name),
            ..
        }) = node
        {
            if let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() {
                self.out.insert(symbol);
            }
        }
        tsp_syntax::visit::walk_declaration(self, node);
    }

    fn visit_class_member(&mut self, node: &'a ClassMember) {
        if let ClassMember::Method {
            is_generator: true,
            name,
            ..
        } = node
        {
            if let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() {
                self.out.insert(symbol);
            }
        }
        tsp_syntax::visit::walk_class_member(self, node);
    }
}

struct Region {
    body: Span,
    handled: BTreeSet<CapabilityKey>,
}

struct RegionCollector<'a> {
    checked: &'a TypeCheckResult,
    out: &'a mut Vec<Region>,
}

impl RegionCollector<'_> {
    fn collect_try(&mut self, body: &BlockStmt, catches: &[CatchClause]) {
        let mut handled = BTreeSet::new();
        for catch in catches {
            if catch.guard.is_some() {
                continue;
            }
            if let Some(CatchBinding::Effect(effect)) = &catch.binding {
                if let Some(info) = self.checked.effect_catches.get(&effect.span) {
                    handled.insert(CapabilityKey::effect(info.effect_type, &info.operation));
                }
            }
        }
        if !handled.is_empty() {
            self.out.push(Region {
                body: body.span,
                handled,
            });
        }
    }
}

impl<'a> Visitor<'a> for RegionCollector<'_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Try(item) = &node.kind {
            self.collect_try(&item.body, &item.catches);
        }
        walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::Try(item) = &node.kind {
            self.collect_try(&item.body, &item.catches);
        }
        walk_expr(self, node);
    }
}

struct CallCollector<'a, 'b> {
    analysis: &'a NameAnalysis,
    checked: &'a TypeCheckResult,
    effects: &'a EffectsResult,
    module: ModuleId,
    generators: &'a HashSet<SymbolId>,
    regions: &'a [Region],
    calls: &'b mut HashSet<tsp_syntax::ast::NodeId>,
    bindings: &'b mut HashMap<SymbolId, Span>,
}

impl CallCollector<'_, '_> {
    fn scoped_call(&self, expr: &Expr) -> Option<SymbolId> {
        let ExprKind::Call { .. } = &expr.kind else {
            return None;
        };
        let symbol = match self.checked.resolved_calls.get(&(self.module, expr.id)) {
            Some(ResolvedCall::Function { symbol, .. }) => *symbol,
            Some(ResolvedCall::Method { owner, name, .. }) => self
                .analysis
                .symbols
                .lookup_member_in_namespace(*owner, name)?,
            _ => return None,
        };
        if !self.generators.contains(&symbol) {
            return None;
        }
        let required: BTreeSet<_> = self
            .effects
            .requirements_of(symbol)
            .iter()
            .filter(|key| key.is_effect())
            .cloned()
            .collect();
        if required.is_empty() {
            return None;
        }
        let mut is_scoped = false;
        for key in self
            .regions
            .iter()
            .filter(|region| span_contains(region.body, expr.span))
            .flat_map(|region| region.handled.iter())
        {
            if required.contains(key) {
                is_scoped = true;
                break;
            }
        }
        is_scoped.then_some(symbol)
    }
}

impl<'a> Visitor<'a> for CallCollector<'_, '_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Variable(variable) = &node.kind {
            if let Some(call) = variable.default.as_deref().and_then(direct_call) {
                if self.scoped_call(call).is_some() {
                    if let tsp_syntax::ast::BindingPattern::Ident { name, .. } = &variable.pattern {
                        if let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() {
                            self.bindings.insert(symbol, call.span);
                        }
                    }
                }
            }
        }
        walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if self.scoped_call(node).is_some() {
            self.calls.insert(node.id);
        }
        walk_expr(self, node);
    }
}

struct EscapeVisitor<'a, 'b> {
    analysis: &'a NameAnalysis,
    module: ModuleId,
    calls: &'b HashSet<tsp_syntax::ast::NodeId>,
    bindings: &'b HashMap<SymbolId, Span>,
    closure_depth: usize,
    allow_direct: bool,
    diagnostics: Vec<(Span, Span)>,
}

impl EscapeVisitor<'_, '_> {
    fn direct_symbol(&self, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Paren(inner) => self.direct_symbol(inner),
            ExprKind::Ident(_) => self
                .analysis
                .value_refs
                .get(&(self.module, expr.id))
                .copied()
                .filter(|symbol| self.bindings.contains_key(symbol)),
            _ => None,
        }
    }

    fn is_generator_value(&self, expr: &Expr) -> bool {
        self.direct_symbol(expr).is_some()
            || matches!(expr.kind, ExprKind::Paren(_))
                && direct_call(expr).is_some_and(|call| self.calls.contains(&call.id))
            || self.calls.contains(&expr.id)
    }

    fn visit_direct(&mut self, expr: &Expr) {
        let previous = std::mem::replace(&mut self.allow_direct, true);
        self.visit_expr(expr);
        self.allow_direct = previous;
    }

    fn report(&mut self, span: Span, declaration: Span) {
        self.diagnostics.push((span, declaration));
    }

    fn visit_call(&mut self, node: &Expr) {
        let ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } = &node.kind
        else {
            unreachable!()
        };
        let direct = std::mem::take(&mut self.allow_direct);
        if self.calls.contains(&node.id) && (!direct || self.closure_depth > 0) {
            self.report(node.span, node.span);
        }

        if let ExprKind::Member { object, .. } = &callee.kind {
            if self.is_generator_value(object) {
                self.visit_direct(object);
            } else {
                self.visit_expr(object);
            }
        } else {
            self.visit_expr(callee);
        }
        for argument in args {
            self.visit_expr(&argument.expr);
        }
        if let Some(block) = trailing_closure {
            self.closure_depth += 1;
            self.visit_block(block);
            self.closure_depth -= 1;
        }
    }
}

impl<'a> Visitor<'a> for EscapeVisitor<'_, '_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        match &node.kind {
            StmtKind::Variable(variable) => {
                if let Some(call) = variable.default.as_deref().and_then(direct_call) {
                    if self.calls.contains(&call.id) {
                        self.visit_direct(call);
                        return;
                    }
                }
            }
            StmtKind::ForOf(ForOfStmt {
                target,
                iterable,
                body,
                ..
            }) => {
                match target.as_ref() {
                    ForTarget::Variable(variable) => {
                        self.visit_binding_pattern(&variable.pattern);
                        if let Some(ty) = &variable.ty {
                            self.visit_type_node(ty);
                        }
                        if let Some(default) = &variable.default {
                            self.visit_expr(default);
                        }
                    }
                    ForTarget::Expr(expr) => self.visit_expr(expr),
                }
                self.visit_direct(iterable);
                self.visit_statement(body);
                return;
            }
            _ => {}
        }
        walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        let direct = std::mem::take(&mut self.allow_direct);
        match &node.kind {
            ExprKind::Ident(_) => {
                if let Some(symbol) = self.direct_symbol(node) {
                    if !direct || self.closure_depth > 0 {
                        self.report(node.span, self.bindings[&symbol]);
                    }
                }
                return;
            }
            ExprKind::Call { .. } => {
                self.allow_direct = direct;
                self.visit_call(node);
                return;
            }
            ExprKind::ArrowFunction(arrow) => {
                self.closure_depth += 1;
                match &arrow.body {
                    ArrowBody::Block(block) => self.visit_block(block),
                    ArrowBody::Expr(expr) => self.visit_expr(expr),
                }
                self.closure_depth -= 1;
                return;
            }
            ExprKind::GeneratorFunction(generator) => {
                self.closure_depth += 1;
                self.visit_block(&generator.body);
                self.closure_depth -= 1;
                return;
            }
            _ => {}
        }
        self.allow_direct = direct;
        walk_expr(self, node);
        self.allow_direct = false;
    }
}
