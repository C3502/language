//! Tracks assignments to locals, including captured aliases.

use std::collections::{HashMap, HashSet};
use tsp_ir::ir::{CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget, LocalId};

/// Collects every local slot that a statement list assigns, including
/// assignments inside inline closures.
///
/// The walker follows closure captures back to the enclosing binding so a
/// variable mutated only from a closure is still widened to `let`.
pub(crate) fn collect_assigned_locals(
    program: &CoreProgram,
    stmts: &[CoreStmt],
) -> HashSet<LocalId> {
    let mut assigned = HashSet::new();
    let aliases = HashMap::new();
    let mut scan = AssignmentScan {
        program,
        assigned: &mut assigned,
    };
    scan.stmts(stmts, &aliases);
    assigned
}

struct AssignmentScan<'a> {
    program: &'a CoreProgram,
    assigned: &'a mut HashSet<LocalId>,
}

impl AssignmentScan<'_> {
    fn stmts(&mut self, stmts: &[CoreStmt], aliases: &HashMap<LocalId, LocalId>) {
        for stmt in stmts {
            self.stmt(stmt, aliases);
        }
    }

    fn stmt(&mut self, stmt: &CoreStmt, aliases: &HashMap<LocalId, LocalId>) {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    self.expr(init, aliases);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(local) => {
                        let resolved = aliases.get(local).copied().unwrap_or(*local);
                        self.assigned.insert(resolved);
                    }
                    CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => self.expr(object, aliases),
                    CoreTarget::Index { object, index } => {
                        self.expr(object, aliases);
                        self.expr(index, aliases);
                    }
                }
                self.expr(value, aliases);
            }
            CoreStmt::Expr(expr) => self.expr(expr, aliases),
            CoreStmt::Block(inner) => self.stmts(inner, aliases),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond, aliases);
                self.stmts(then_branch, aliases);
                self.stmts(else_branch, aliases);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    self.expr(cond, aliases);
                }
                self.stmts(body, aliases);
                self.stmts(step, aliases);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                ..
            } => {
                self.stmts(body, aliases);
                self.stmts(catch_body, aliases);
                self.stmts(finally_body, aliases);
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreStmt::Trap { .. } => {}
        }
    }

    fn expr(&mut self, expr: &CoreExpr, aliases: &HashMap<LocalId, LocalId>) {
        match &expr.kind {
            CoreExprKind::Const(_)
            | CoreExprKind::Local(_)
            | CoreExprKind::Global(_)
            | CoreExprKind::FuncRef(_)
            | CoreExprKind::ClassRef(_)
            | CoreExprKind::This
            | CoreExprKind::Super
            | CoreExprKind::StdBuiltin { .. } => {}
            CoreExprKind::Unary { operand, .. } => self.expr(operand, aliases),
            CoreExprKind::Binary { left, right, .. } => {
                self.expr(left, aliases);
                self.expr(right, aliases);
            }
            CoreExprKind::Call { callee, args } | CoreExprKind::NewValue { callee, args, .. } => {
                self.expr(callee, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::CallMethod { object, args, .. } => {
                self.expr(object, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::New { args, .. } => {
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::MethodGroup { object, .. } | CoreExprKind::MemberGet { object, .. } => {
                self.expr(object, aliases)
            }
            CoreExprKind::IndexGet { object, index, .. } => {
                self.expr(object, aliases);
                self.expr(index, aliases);
            }
            CoreExprKind::MakeArray(elements) | CoreExprKind::MakeTuple { elements, .. } => {
                for element in elements {
                    self.expr(element, aliases);
                }
            }
            CoreExprKind::MakeClosure { func, captures } => {
                if let Some(function) = self.program.function(*func) {
                    let mut inner_aliases = HashMap::new();
                    for (capture, outer) in function.captures.iter().zip(captures.iter()) {
                        let resolved = aliases.get(outer).copied().unwrap_or(*outer);
                        inner_aliases.insert(capture.local, resolved);
                    }
                    self.stmts(&function.body, &inner_aliases);
                }
            }
            CoreExprKind::MakeEnum { payload, .. } => {
                for item in payload {
                    self.expr(item, aliases);
                }
            }
            CoreExprKind::EnumTag(value)
            | CoreExprKind::EnumField { value, .. }
            | CoreExprKind::InstanceOf { value, .. }
            | CoreExprKind::CheckedCast { value, .. }
            | CoreExprKind::Await(value) => self.expr(value, aliases),
            CoreExprKind::Yield { value, .. } => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                self.expr(cond, aliases);
                self.expr(then_expr, aliases);
                self.expr(else_expr, aliases);
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.stmts(stmts, aliases);
                self.expr(tail, aliases);
            }
        }
    }
}
