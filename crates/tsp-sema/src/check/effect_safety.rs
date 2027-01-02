//! Flow and escape checks for control-flow effect handlers and effect handles.
//!
//! These checks run after type checking, when every use site has a stable
//! symbol identity and the instantiated `CatchContext` type is known.

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    ArrowBody, BindingPattern, BlockStmt, CatchBinding, Expr, ExprKind, ForTarget, MatchArmBody,
    Statement, StmtKind, TryExpr, TryStmt, YieldValue,
};
use tsp_syntax::visit::{walk_expr, walk_statement, Visitor};

use super::TypeCheckResult;
use crate::module_graph::ModuleId;
use crate::symbol::{SymbolId, SymbolTable};
use crate::ty::{Type, TypeWorld};
use crate::NameAnalysis;

pub(crate) fn check_effect_safety(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> DiagnosticBag {
    let mut pass = SafetyPass {
        analysis,
        world,
        checked,
        diagnostics: DiagnosticBag::new(),
        reported: HashSet::new(),
    };
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        let ast = &module.ast;
        pass.check_module(module.id, ast);
    }
    pass.diagnostics
}

struct SafetyPass<'a> {
    analysis: &'a NameAnalysis,
    world: &'a TypeWorld,
    checked: &'a TypeCheckResult,
    diagnostics: DiagnosticBag,
    reported: HashSet<(u8, SymbolId, Span)>,
}

impl<'a> SafetyPass<'a> {
    fn symbols(&self) -> &SymbolTable {
        &self.analysis.symbols
    }

    fn report(&mut self, code: &'static str, symbol: SymbolId, span: Span, message: &str) {
        if !self.reported.insert((code.as_bytes()[1], symbol, span)) {
            return;
        }
        self.diagnostics.push(
            Diagnostic::error(message.to_owned())
                .with_code(code)
                .with_primary(span, "invalid use of a control-flow effect binding"),
        );
    }

    fn check_module(&mut self, module: ModuleId, ast: &'a tsp_syntax::ast::SourceFile) {
        let mut handles = Vec::new();
        // Module-item declarations were not visited above. Use a visitor so
        // local handles inside functions, methods, namespaces and nested
        // blocks are all included.
        let mut collector = HandleCollector {
            analysis: self.analysis,
            world: self.world,
            checked: self.checked,
            out: Vec::new(),
        };
        collector.visit_source_file(ast);
        handles.extend(collector.out);

        let mut seen = HashSet::new();
        for (symbol, declaration, name_span) in handles {
            if seen.insert(symbol) {
                self.check_handle(module, symbol, declaration, name_span, ast);
            }
        }

        let mut collector = ResumeCollector {
            analysis: self.analysis,
            checked: self.checked,
            out: Vec::new(),
        };
        collector.visit_source_file(ast);
        for (symbol, body, declaration) in collector.out {
            self.check_resume(module, symbol, body, declaration);
        }
    }

    fn check_handle(
        &mut self,
        module: ModuleId,
        symbol: SymbolId,
        declaration: Span,
        _name_span: Span,
        ast: &'a tsp_syntax::ast::SourceFile,
    ) {
        let name = self.symbols().symbol(symbol).name.clone();
        let mut visitor = EscapeVisitor {
            analysis: self.analysis,
            module,
            target: symbol,
            kind: TargetKind::Handle,
            closure_depth: 0,
            declared_closure_depth: 0,
            violations: Vec::new(),
        };
        visitor.visit_source_file(ast);
        let mut violations = visitor.violations;
        violations.sort_by_key(|item| (item.0.start, item.0.end));
        violations.dedup();
        for (span, reason) in violations {
            self.report(
                "E3086",
                symbol,
                span,
                &format!(
                    "effect handle `{name}` may only be used for a direct operation call `{name}.op(...)`; {reason} is not allowed"
                ),
            );
            let _ = declaration;
        }
    }

    fn check_resume(
        &mut self,
        module: ModuleId,
        symbol: SymbolId,
        body: &'a BlockStmt,
        _declaration: Span,
    ) {
        let name = self.symbols().symbol(symbol).name.clone();
        let mut visitor = EscapeVisitor {
            analysis: self.analysis,
            module,
            target: symbol,
            kind: TargetKind::Resume,
            closure_depth: 0,
            declared_closure_depth: 0,
            violations: Vec::new(),
        };
        visitor.visit_block(body);
        let mut violations = visitor.violations;
        violations.sort_by_key(|item| (item.0.start, item.0.end));
        violations.dedup();
        for (span, reason) in violations {
            self.report(
                "E3085",
                symbol,
                span,
                &format!(
                    "`{name}` is a non-escaping `CatchContext` and may only be used for direct `{name}.resume(...)` or `{name}.throw(...)` calls; {reason} is not allowed"
                ),
            );
        }

        let mut calls = ResumeCalls {
            analysis: self.analysis,
            module,
            target: symbol,
            diagnostics: Vec::new(),
        };
        calls.count_block(body, 0);
        for span in calls.diagnostics {
            self.report(
                "E3084",
                symbol,
                span,
                &format!(
                    "`{name}` is one-shot: `{name}.resume(...)` and `{name}.throw(...)` share a single continuation and may be called at most once on any execution path"
                ),
            );
        }
    }
}

/// Finds uses of a handle or `ctx` binding outside the one legal direct-call
/// position. It also rejects a legal invocation nested in a closure, because
/// that closure captures a non-escaping control-flow value.
#[derive(Clone, Copy)]
enum TargetKind {
    Handle,
    Resume,
}

struct EscapeVisitor<'a> {
    analysis: &'a NameAnalysis,
    module: ModuleId,
    target: SymbolId,
    kind: TargetKind,
    closure_depth: usize,
    /// Closure nesting depth at which the tracked handle was declared. A
    /// handle declared inside a closure may be used directly inside that same
    /// closure; only escaping into a deeper closure is illegal.
    declared_closure_depth: usize,
    violations: Vec<(Span, &'static str)>,
}

impl<'a> Visitor<'a> for EscapeVisitor<'a> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if matches!(self.kind, TargetKind::Handle) {
            if let StmtKind::Variable(variable) = &node.kind {
                if let BindingPattern::Ident { name, .. } = &variable.pattern {
                    if self.analysis.span_refs.get(&name.span).copied() == Some(self.target) {
                        self.declared_closure_depth = self.closure_depth;
                    }
                }
            }
        }
        walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        match &node.kind {
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                let direct =
                    callee_symbol(self.analysis, self.module, callee, self.kind, self.target);
                if direct {
                    if self.closure_depth > self.declared_closure_depth {
                        self.violations
                            .push((node.span, "capturing it in a closure"));
                    }
                    // Visit only the argument list. The callee itself consists
                    // solely of the permitted direct reference.
                    for argument in args {
                        self.visit_expr(&argument.expr);
                    }
                    if let Some(block) = trailing_closure {
                        self.closure_depth += 1;
                        self.visit_block(block);
                        self.closure_depth -= 1;
                    }
                    return;
                }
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
            ExprKind::Ident(_) => {
                if self
                    .analysis
                    .value_refs
                    .get(&(self.module, node.id))
                    .copied()
                    == Some(self.target)
                {
                    self.violations.push((
                        node.span,
                        match self.kind {
                            TargetKind::Resume => "using the context as a value",
                            TargetKind::Handle => "using the handle as a value",
                        },
                    ));
                }
                return;
            }
            ExprKind::Member { object, .. }
                if matches!(self.kind, TargetKind::Resume)
                    && matches!(unwrap_parens(object).kind, ExprKind::Ident(_))
                    && self
                        .analysis
                        .value_refs
                        .get(&(self.module, unwrap_parens(object).id))
                        .copied()
                        == Some(self.target) =>
            {
                self.violations.push((
                    node.span,
                    "reading a method as a detached value without calling it",
                ));
                return;
            }
            _ => {}
        }
        walk_expr(self, node);
    }
}

fn unwrap_parens(expr: &Expr) -> &Expr {
    match &expr.kind {
        ExprKind::Paren(inner) => unwrap_parens(inner),
        _ => expr,
    }
}

/// Whether `callee` is the one direct-call spelling permitted for `kind`.
fn callee_symbol(
    analysis: &NameAnalysis,
    module: ModuleId,
    callee: &Expr,
    kind: TargetKind,
    target: SymbolId,
) -> bool {
    let unwrap = unwrap_parens;
    match kind {
        // `ctx.resume(...)` / `ctx.throw(...)` direct member calls only.
        TargetKind::Resume => {
            let ExprKind::Member {
                object, property, ..
            } = &unwrap(callee).kind
            else {
                return false;
            };
            if !matches!(property.name.as_str(), "resume" | "throw") {
                return false;
            }
            let ExprKind::Ident(_) = &unwrap(object).kind else {
                return false;
            };
            analysis
                .value_refs
                .get(&(module, unwrap(object).id))
                .copied()
                == Some(target)
        }
        TargetKind::Handle => {
            let ExprKind::Member { object, .. } = &unwrap(callee).kind else {
                return false;
            };
            let ExprKind::Ident(_) = &unwrap(object).kind else {
                return false;
            };
            analysis
                .value_refs
                .get(&(module, unwrap(object).id))
                .copied()
                == Some(target)
        }
    }
}

struct HandleCollector<'a, 'b> {
    analysis: &'a NameAnalysis,
    world: &'a TypeWorld,
    checked: &'b TypeCheckResult,
    out: Vec<(SymbolId, Span, Span)>,
}

impl<'a> Visitor<'a> for HandleCollector<'_, '_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Variable(variable) = &node.kind {
            let injected = node.annotations.iter().any(|annotation| {
                matches!(
                    self.checked.capability_annotations.get(&annotation.span),
                    Some(crate::check::CapabilityAnnotation::InjectBinding { .. })
                )
            });
            if injected {
                if let BindingPattern::Ident { name, .. } = &variable.pattern {
                    if let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() {
                        let ty = self
                            .checked
                            .binding_types
                            .get(&symbol)
                            .or_else(|| self.world.value_types.get(&symbol))
                            .copied();
                        let is_effect = ty.is_some_and(|ty| {
                            matches!(
                                self.world.arena.get(ty),
                                Type::Nominal { symbol, .. }
                                    if self.world.registry.is_effect(*symbol)
                            )
                        });
                        if is_effect {
                            self.out.push((symbol, node.span, name.span));
                        }
                    }
                }
            }
        }
        tsp_syntax::visit::walk_statement(self, node);
    }
}

struct ResumeCollector<'a, 'b> {
    analysis: &'a NameAnalysis,
    checked: &'b TypeCheckResult,
    out: Vec<(SymbolId, &'a BlockStmt, Span)>,
}

impl<'a> ResumeCollector<'a, '_> {
    fn collect_try(&mut self, body: &'a BlockStmt, catches: &'a [tsp_syntax::ast::CatchClause]) {
        let _ = body;
        for catch in catches {
            if let Some(CatchBinding::Effect(effect)) = &catch.binding {
                if let Some(info) = self.checked.effect_catches.get(&effect.span) {
                    let _ = info;
                    if let Some(symbol) = self.analysis.span_refs.get(&effect.resume.span).copied()
                    {
                        self.out.push((symbol, &catch.body, effect.resume.span));
                    }
                }
            }
        }
    }
}

impl<'a> Visitor<'a> for ResumeCollector<'a, '_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Try(item) = &node.kind {
            self.collect_try(&item.body, &item.catches);
        }
        tsp_syntax::visit::walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::Try(item) = &node.kind {
            self.collect_try(&item.body, &item.catches);
        }
        walk_expr(self, node);
    }
}

struct ResumeCalls<'a> {
    analysis: &'a NameAnalysis,
    module: ModuleId,
    target: SymbolId,
    diagnostics: Vec<Span>,
}

impl<'a> ResumeCalls<'a> {
    fn is_call(&self, callee: &Expr) -> bool {
        callee_symbol(
            self.analysis,
            self.module,
            callee,
            TargetKind::Resume,
            self.target,
        )
    }

    fn count_block(&mut self, block: &BlockStmt, mut count: u8) -> u8 {
        for statement in &block.statements {
            count = self.count_statement(statement, count);
        }
        count
    }

    fn count_statement(&mut self, statement: &Statement, mut count: u8) -> u8 {
        match &statement.kind {
            StmtKind::Block(block) => self.count_block(block, count),
            StmtKind::Variable(item) => item
                .default
                .as_ref()
                .map_or(count, |expr| self.count_expr(expr, count)),
            StmtKind::If(item) => {
                count = self.count_expr(&item.condition, count);
                let yes = self.count_statement(&item.then_branch, count);
                let no = item
                    .else_branch
                    .as_ref()
                    .map_or(count, |branch| self.count_statement(branch, count));
                yes.max(no)
            }
            StmtKind::While(item) => {
                self.reject_expr(&item.condition);
                self.reject_stmt(&item.body);
                count
            }
            StmtKind::DoWhile(item) => {
                self.reject_stmt(&item.body);
                self.reject_expr(&item.condition);
                count
            }
            StmtKind::For(item) => {
                if let Some(init) = &item.init {
                    match init.as_ref() {
                        ForTarget::Variable(variable) => {
                            if let Some(default) = &variable.default {
                                count = self.count_expr(default, count);
                            }
                        }
                        ForTarget::Expr(expr) => count = self.count_expr(expr, count),
                    }
                }
                if let Some(condition) = &item.condition {
                    self.reject_expr(condition);
                }
                if let Some(update) = &item.update {
                    self.reject_expr(update);
                }
                self.reject_stmt(&item.body);
                count
            }
            StmtKind::ForIn(item) => {
                self.reject_expr(&item.iterable);
                self.reject_stmt(&item.body);
                count
            }
            StmtKind::ForOf(item) => {
                self.reject_expr(&item.iterable);
                self.reject_stmt(&item.body);
                count
            }
            StmtKind::Return(item) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                    return self.count_expr(expr, count);
                }
                count
            }
            StmtKind::Throw(item) => self.count_expr(&item.value, count),
            StmtKind::Try(item) => self.count_try(item, count),
            StmtKind::Expr { expr, .. } => self.count_expr(expr, count),
            _ => count,
        }
    }

    fn count_try(&mut self, item: &TryStmt, count: u8) -> u8 {
        let after_body = self.count_block(&item.body, count);
        let mut branch = after_body;
        for catch in &item.catches {
            let local = self.count_block(&catch.body, after_body);
            branch = branch.max(local);
        }
        item.finally
            .as_ref()
            .map_or(branch, |block| self.count_block(block, branch))
    }

    fn count_expr(&mut self, expr: &Expr, mut count: u8) -> u8 {
        match &expr.kind {
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::Quote(_)
            | ExprKind::ArrowFunction(_)
            | ExprKind::GeneratorFunction(_) => count,
            ExprKind::Paren(inner)
            | ExprKind::Await(inner)
            | ExprKind::Unary { operand: inner, .. }
            | ExprKind::Update { operand: inner, .. }
            | ExprKind::As { expr: inner, .. }
            | ExprKind::InstanceOf { expr: inner, .. } => self.count_expr(inner, count),
            ExprKind::Yield { value, .. } => match value {
                Some(YieldValue::Expr(inner)) => self.count_expr(inner, count),
                _ => count,
            },
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    count = self.count_expr(&element.expr, count);
                }
                count
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    count = self.count_expr(tag, count);
                }
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                        count = self.count_expr(&part.expr, count);
                    }
                }
                count
            }
            ExprKind::Binary { left, right, .. } => {
                count = self.count_expr(left, count);
                self.count_expr(right, count)
            }
            ExprKind::Assign { left, right, .. } => {
                count = self.count_expr(left, count);
                self.count_expr(right, count)
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                count = self.count_expr(condition, count);
                let yes = self.count_expr(then_branch, count);
                let no = self.count_expr(else_branch, count);
                yes.max(no)
            }
            ExprKind::Member { object, .. } => self.count_expr(object, count),
            ExprKind::Index { object, index, .. } => {
                count = self.count_expr(object, count);
                self.count_expr(index, count)
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                if self.is_call(callee) {
                    if count >= 1 {
                        self.diagnostics.push(expr.span);
                    }
                    count = count.saturating_add(1);
                } else {
                    count = self.count_expr(callee, count);
                }
                for argument in args {
                    count = self.count_expr(&argument.expr, count);
                }
                if let Some(block) = trailing_closure {
                    count = self.count_block(block, count);
                }
                count
            }
            ExprKind::Match(matched) => {
                count = self.count_expr(&matched.scrutinee, count);
                let mut branch = count;
                for arm in &matched.arms {
                    let local = match &arm.body {
                        MatchArmBody::Expr(expr) => self.count_expr(expr, count),
                        MatchArmBody::Block(block) => self.count_block(block, count),
                    };
                    branch = branch.max(local);
                }
                branch
            }
            ExprKind::Try(item) => self.count_try_expr(item, count),
        }
    }

    fn count_try_expr(&mut self, item: &TryExpr, count: u8) -> u8 {
        let after_body = self.count_block(&item.body, count);
        let mut branch = after_body;
        for catch in &item.catches {
            let local = self.count_block(&catch.body, after_body);
            branch = branch.max(local);
        }
        item.finally
            .as_ref()
            .map_or(branch, |block| self.count_block(block, branch))
    }

    fn reject_expr<'b>(&mut self, expr: &'b Expr)
    where
        'a: 'b,
    {
        let mut finder = ResumeFind {
            analysis: self.analysis,
            module: self.module,
            target: self.target,
            found: Vec::new(),
        };
        finder.visit_expr(expr);
        self.diagnostics.extend(finder.found);
    }

    fn reject_stmt<'b>(&mut self, statement: &'b Statement)
    where
        'a: 'b,
    {
        let mut finder = ResumeFind {
            analysis: self.analysis,
            module: self.module,
            target: self.target,
            found: Vec::new(),
        };
        finder.visit_statement(statement);
        self.diagnostics.extend(finder.found);
    }
}

struct ResumeFind<'a> {
    analysis: &'a NameAnalysis,
    module: ModuleId,
    target: SymbolId,
    found: Vec<Span>,
}

impl<'a> Visitor<'a> for ResumeFind<'a> {
    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::Call { callee, .. } = &node.kind {
            if callee_symbol(
                self.analysis,
                self.module,
                callee,
                TargetKind::Resume,
                self.target,
            ) {
                self.found.push(node.span);
            }
        }
        walk_expr(self, node);
    }
}
