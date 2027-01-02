//! Escape/usage scanning for `@Forward` callback parameters.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BlockStmt, Expr, ExprKind, ForTarget, MatchArmBody, Statement, StmtKind, VariableStmt,
};

use crate::check::{CallArgument, ResolvedCall, TypeCheckResult};
use crate::symbol::SymbolId;
use crate::ty::{TypeId, TypeWorld};
use crate::NameAnalysis;

use super::{ModuleId, ParamInfo, Usage};

pub(super) struct UsageScanner<'a> {
    analysis: &'a NameAnalysis,
    world: &'a TypeWorld,
    checked: &'a TypeCheckResult,
    module: ModuleId,
    by_symbol: HashMap<SymbolId, usize>,
    pub(super) usage: Vec<Usage>,
}

impl<'a> UsageScanner<'a> {
    pub(super) fn new(
        analysis: &'a NameAnalysis,
        world: &'a TypeWorld,
        checked: &'a TypeCheckResult,
        module: ModuleId,
        params: &'a [ParamInfo],
    ) -> Self {
        let by_symbol = params
            .iter()
            .enumerate()
            .map(|(slot, param)| (param.symbol, slot))
            .collect();
        Self {
            analysis,
            world,
            checked,
            module,
            by_symbol,
            usage: params.iter().map(|_| Usage::default()).collect(),
        }
    }

    pub(super) fn scan_block(&mut self, block: &BlockStmt, nested: bool) {
        for statement in &block.statements {
            self.scan_statement(statement, nested);
        }
    }

    pub(super) fn scan_statement(&mut self, statement: &Statement, nested: bool) {
        match &statement.kind {
            StmtKind::Block(block) => self.scan_block(block, nested),
            StmtKind::Variable(variable) => self.scan_variable(variable, nested),
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::If(if_stmt) => {
                self.scan_expr(&if_stmt.condition, nested);
                self.scan_statement(&if_stmt.then_branch, nested);
                if let Some(branch) = &if_stmt.else_branch {
                    self.scan_statement(branch, nested);
                }
            }
            StmtKind::While(while_stmt) => {
                self.scan_expr(&while_stmt.condition, nested);
                self.scan_statement(&while_stmt.body, nested);
            }
            StmtKind::DoWhile(do_while) => {
                self.scan_statement(&do_while.body, nested);
                self.scan_expr(&do_while.condition, nested);
            }
            StmtKind::For(for_stmt) => {
                if let Some(init) = &for_stmt.init {
                    match init.as_ref() {
                        ForTarget::Variable(variable) => {
                            if let Some(default) = &variable.default {
                                self.scan_expr(default, nested);
                            }
                        }
                        ForTarget::Expr(expr) => self.scan_expr(expr, nested),
                    }
                }
                if let Some(condition) = &for_stmt.condition {
                    self.scan_expr(condition, nested);
                }
                if let Some(update) = &for_stmt.update {
                    self.scan_expr(update, nested);
                }
                self.scan_statement(&for_stmt.body, nested);
            }
            StmtKind::ForIn(for_in) => {
                self.scan_for_target(&for_in.target, nested);
                self.scan_expr(&for_in.iterable, nested);
                self.scan_statement(&for_in.body, nested);
            }
            StmtKind::ForOf(for_of) => {
                self.scan_for_target(&for_of.target, nested);
                self.scan_expr(&for_of.iterable, nested);
                self.scan_statement(&for_of.body, nested);
            }
            StmtKind::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &return_stmt.value {
                    self.scan_expr(expr, nested);
                }
            }
            StmtKind::Throw(throw_stmt) => self.scan_expr(&throw_stmt.value, nested),
            StmtKind::Try(try_stmt) => {
                self.scan_block(&try_stmt.body, nested);
                for catch in &try_stmt.catches {
                    if let Some(guard) = &catch.guard {
                        self.scan_expr(guard, nested);
                    }
                    self.scan_block(&catch.body, nested);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.scan_block(finally, nested);
                }
            }
            StmtKind::Expr { expr, .. } => self.scan_expr(expr, nested),
            StmtKind::Decl(declaration) => self.scan_declaration_capture(declaration),
        }
    }

    pub(super) fn scan_variable(&mut self, variable: &VariableStmt, nested: bool) {
        if let Some(default) = &variable.default {
            self.scan_expr(default, nested);
        }
    }

    pub(super) fn scan_for_target(&mut self, target: &ForTarget, nested: bool) {
        match target {
            ForTarget::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.scan_expr(default, nested);
                }
            }
            ForTarget::Expr(expr) => self.scan_expr(expr, nested),
        }
    }

    pub(super) fn scan_expr(&mut self, expr: &Expr, nested: bool) {
        match &expr.kind {
            ExprKind::Literal(_) | ExprKind::This | ExprKind::Super | ExprKind::Import(_) => {}
            ExprKind::Ident(ident) => self.reference(expr.id, ident, nested),
            ExprKind::Paren(inner)
            | ExprKind::Unary { operand: inner, .. }
            | ExprKind::Update { operand: inner, .. }
            | ExprKind::Await(inner)
            | ExprKind::As { expr: inner, .. }
            | ExprKind::InstanceOf { expr: inner, .. } => self.scan_expr(inner, nested),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.scan_expr(&element.expr, nested);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    self.scan_expr(tag, nested);
                }
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                        self.scan_expr(&interpolation.expr, nested);
                    }
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.scan_expr(left, nested);
                self.scan_expr(right, nested);
            }
            ExprKind::Assign { left, right, .. } => {
                self.scan_expr(left, nested);
                self.scan_expr(right, nested);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.scan_expr(condition, nested);
                self.scan_expr(then_branch, nested);
                self.scan_expr(else_branch, nested);
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(inner)) = value {
                    self.scan_expr(inner, nested);
                }
            }
            ExprKind::Member { object, .. } => self.scan_expr(object, nested),
            ExprKind::Index { object, index, .. } => {
                self.scan_expr(object, nested);
                self.scan_expr(index, nested);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                if !nested {
                    if let Some((_, node)) = direct_ident(callee) {
                        if let Some(slot) = self.reference_slot(node) {
                            self.usage[slot].allowed = true;
                        } else {
                            self.scan_expr(callee, nested);
                        }
                    } else {
                        self.scan_expr(callee, nested);
                    }
                } else {
                    self.scan_expr(callee, nested);
                }

                for argument in args {
                    let direct = direct_ident(&argument.expr);
                    if !nested
                        && !argument.is_spread
                        && direct.is_some_and(|(_, node)| {
                            self.reference_slot(node).is_some_and(|slot| {
                                self.is_inject_argument(expr, &argument.expr, slot)
                            })
                        })
                    {
                        let (_, node) = direct.expect("checked above");
                        let slot = self.reference_slot(node).expect("checked above");
                        self.usage[slot].allowed = true;
                    } else {
                        self.scan_expr(&argument.expr, nested);
                    }
                }
                if let Some(body) = trailing_closure {
                    self.scan_block(body, true);
                }
            }
            ExprKind::ArrowFunction(arrow) => self.scan_arrow(arrow),
            ExprKind::GeneratorFunction(generator) => self.scan_generator(generator),
            ExprKind::Match(matched) => {
                self.scan_expr(&matched.scrutinee, nested);
                for arm in &matched.arms {
                    if let Some(guard) = &arm.guard {
                        self.scan_expr(guard, nested);
                    }
                    match &arm.body {
                        MatchArmBody::Block(block) => self.scan_block(block, nested),
                        MatchArmBody::Expr(body) => self.scan_expr(body, nested),
                    }
                }
            }
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.scan_expr(&interpolation.expr, nested);
                    }
                }
            }
            ExprKind::Try(try_expr) => {
                self.scan_block(&try_expr.body, nested);
                for catch in &try_expr.catches {
                    if let Some(guard) = &catch.guard {
                        self.scan_expr(guard, nested);
                    }
                    self.scan_block(&catch.body, nested);
                }
                if let Some(finally) = &try_expr.finally {
                    self.scan_block(finally, nested);
                }
            }
        }
    }

    pub(super) fn reference_slot(&self, node: tsp_syntax::ast::NodeId) -> Option<usize> {
        let symbol = self
            .analysis
            .value_refs
            .get(&(self.module, node))
            .copied()?;
        self.by_symbol.get(&symbol).copied()
    }

    pub(super) fn reference(
        &mut self,
        node: tsp_syntax::ast::NodeId,
        ident: &tsp_syntax::ast::Ident,
        nested: bool,
    ) {
        if let Some(slot) = self.reference_slot(node) {
            if nested {
                self.escape(slot, ident.span);
            } else if self.usage[slot].escape.is_none() {
                // A bare reference is an escape. Allowed direct calls and
                // forwarding sites are consumed by their parent Call node.
                self.usage[slot].escape = Some(ident.span);
            }
        }
    }

    pub(super) fn escape(&mut self, slot: usize, span: Span) {
        if self.usage[slot].escape.is_none() {
            self.usage[slot].escape = Some(span);
        }
    }

    pub(super) fn is_inject_argument(&self, call: &Expr, argument: &Expr, _slot: usize) -> bool {
        let key = (self.module, call.id);
        let Some(slots) = self.checked.call_argument_slots.get(&key) else {
            return false;
        };
        let Some(call_slot) = slots
            .iter()
            .find(|slot| matches!(slot.argument, CallArgument::Expr(node) if node == argument.id))
        else {
            return false;
        };
        let ExprKind::Call { callee, .. } = &call.kind else {
            return false;
        };
        let inject_params =
            selected_inject_params(self.world, self.checked, self.module, call, callee);
        inject_params.contains(&call_slot.param_index)
    }
}

pub(super) fn direct_ident(
    expr: &Expr,
) -> Option<(&tsp_syntax::ast::Ident, tsp_syntax::ast::NodeId)> {
    let mut expr = expr;
    loop {
        match &expr.kind {
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => expr = inner,
            ExprKind::Ident(ident) => return Some((ident, expr.id)),
            _ => return None,
        }
    }
}

pub(super) fn selected_inject_params(
    world: &TypeWorld,
    checked: &TypeCheckResult,
    module: ModuleId,
    call: &Expr,
    callee: &Expr,
) -> Vec<usize> {
    let resolved = checked.resolved_calls.get(&(module, call.id));
    let callee_ty = checked
        .expr_types
        .get(&(module, callee.id))
        .copied()
        .unwrap_or(TypeId::UNKNOWN);
    let mut params = match resolved {
        Some(ResolvedCall::Function {
            symbol,
            overload_index,
        }) => checked
            .binding_types
            .get(symbol)
            .copied()
            .or_else(|| world.value_types.get(symbol).copied())
            .map(|ty| {
                crate::effects::callable_forward_params_in(
                    &world.arena,
                    &world.registry,
                    ty,
                    Some(*overload_index),
                )
            })
            .unwrap_or_default(),
        Some(ResolvedCall::Method {
            owner,
            name,
            overload_index,
        }) => world
            .registry
            .member(*owner, name)
            .and_then(|member| member.overloads.get(*overload_index))
            .map(|signature| {
                crate::effects::callable_forward_params_in(
                    &world.arena,
                    &world.registry,
                    signature.ty,
                    None,
                )
            })
            .unwrap_or_default(),
        Some(ResolvedCall::Constructor {
            class_symbol,
            overload_index,
        }) => world
            .registry
            .class(*class_symbol)
            .and_then(|class| class.constructors.get(*overload_index))
            .map(|constructor| {
                let mut params = constructor.inject_params.clone();
                params.extend(constructor.throws_params.iter().copied());
                params
            })
            .unwrap_or_default(),
        Some(ResolvedCall::ConstructValue { targets }) => {
            let mut out = Vec::new();
            for (class, index) in targets {
                if let Some(constructor) = world
                    .registry
                    .class(*class)
                    .and_then(|class| class.constructors.get(*index))
                {
                    out.extend(constructor.inject_params.iter().copied());
                    out.extend(constructor.throws_params.iter().copied());
                }
            }
            out
        }
        Some(ResolvedCall::OverloadValue { index }) => crate::effects::callable_forward_params_in(
            &world.arena,
            &world.registry,
            callee_ty,
            Some(*index),
        ),
        _ => crate::effects::callable_forward_params_in(
            &world.arena,
            &world.registry,
            callee_ty,
            None,
        ),
    };
    params.sort_unstable();
    params.dedup();
    params
}
