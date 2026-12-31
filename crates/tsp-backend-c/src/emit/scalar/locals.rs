//! Local-variable collection shared by the standalone and fast analyses.
//!
//! Both analyses need a map from every local binding to its semantic `TypeId`
//! before solving constraints.  The traversal is identical except that the
//! standalone subset also walks class and array operations while the runtime
//! fast path rejects them outright.

use std::collections::HashMap;

use tsp_ir::{CoreExpr, CoreExprKind, CoreFunction, CoreStmt, CoreTarget, LocalId};
use tsp_sema::ty::TypeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalsMode {
    /// The standalone subset: also descends into classes, arrays, and members.
    Standalone,
    /// The runtime fast path: only pure scalar expressions are supported.
    Fast,
}

impl LocalsMode {
    fn allows_objects(self) -> bool {
        matches!(self, Self::Standalone)
    }
}

pub(crate) fn collect_locals_function(
    function: &CoreFunction,
    locals: &mut HashMap<LocalId, TypeId>,
    mode: LocalsMode,
) -> Result<(), ()> {
    for stmt in &function.body {
        collect_locals_stmt(stmt, locals, mode)?;
    }
    Ok(())
}

pub(crate) fn collect_locals_stmt(
    stmt: &CoreStmt,
    locals: &mut HashMap<LocalId, TypeId>,
    mode: LocalsMode,
) -> Result<(), ()> {
    match stmt {
        CoreStmt::Let {
            local, ty, init, ..
        } => {
            if let Some(previous) = locals.insert(*local, *ty) {
                if previous != *ty {
                    return Err(());
                }
            }
            if let Some(init) = init {
                collect_locals_expr(init, locals, mode)?;
            }
            Ok(())
        }
        CoreStmt::Assign { target, value } => {
            collect_locals_expr(value, locals, mode)?;
            match target {
                CoreTarget::Local(_) | CoreTarget::Global(_) => Ok(()),
                CoreTarget::Member { object, .. } if mode.allows_objects() => {
                    collect_locals_expr(object, locals, mode)
                }
                CoreTarget::Index { object, index } if mode.allows_objects() => {
                    collect_locals_expr(object, locals, mode)?;
                    collect_locals_expr(index, locals, mode)
                }
                CoreTarget::Member { .. } | CoreTarget::Index { .. } => Err(()),
            }
        }
        CoreStmt::Expr(expr) => collect_locals_expr(expr, locals, mode),
        CoreStmt::Block(stmts) => {
            for stmt in stmts {
                collect_locals_stmt(stmt, locals, mode)?;
            }
            Ok(())
        }
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            collect_locals_expr(cond, locals, mode)?;
            for stmt in then_branch.iter().chain(else_branch) {
                collect_locals_stmt(stmt, locals, mode)?;
            }
            Ok(())
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if let Some(cond) = cond {
                collect_locals_expr(cond, locals, mode)?;
            }
            for stmt in body.iter().chain(step) {
                collect_locals_stmt(stmt, locals, mode)?;
            }
            Ok(())
        }
        CoreStmt::Return(Some(expr)) => collect_locals_expr(expr, locals, mode),
        CoreStmt::Break(_)
        | CoreStmt::Continue(_)
        | CoreStmt::Return(None)
        | CoreStmt::Trap { .. } => Ok(()),
        CoreStmt::Try { .. } | CoreStmt::Throw(_) => Err(()),
    }
}

pub(crate) fn collect_locals_expr(
    expr: &CoreExpr,
    locals: &mut HashMap<LocalId, TypeId>,
    mode: LocalsMode,
) -> Result<(), ()> {
    match &expr.kind {
        CoreExprKind::Const(_) | CoreExprKind::Local(_) | CoreExprKind::FuncRef(_) => Ok(()),
        CoreExprKind::Global(_) | CoreExprKind::This | CoreExprKind::StdBuiltin { .. } => {
            if mode.allows_objects() {
                Ok(())
            } else {
                Err(())
            }
        }
        CoreExprKind::Unary { operand, .. } => collect_locals_expr(operand, locals, mode),
        CoreExprKind::Binary { left, right, .. } => {
            collect_locals_expr(left, locals, mode)?;
            collect_locals_expr(right, locals, mode)
        }
        CoreExprKind::Call { callee, args } => {
            if !matches!(callee.kind, CoreExprKind::FuncRef(_)) {
                return Err(());
            }
            for arg in args {
                collect_locals_expr(arg, locals, mode)?;
            }
            Ok(())
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            if !mode.allows_objects() {
                return Err(());
            }
            if !matches!(object.kind, CoreExprKind::StdBuiltin { .. }) {
                collect_locals_expr(object, locals, mode)?;
            }
            for arg in args {
                collect_locals_expr(arg, locals, mode)?;
            }
            Ok(())
        }
        CoreExprKind::New { args, .. } | CoreExprKind::MakeArray(args) => {
            if !mode.allows_objects() {
                return Err(());
            }
            for arg in args {
                collect_locals_expr(arg, locals, mode)?;
            }
            Ok(())
        }
        CoreExprKind::MemberGet { object, .. } => {
            if !mode.allows_objects() {
                return Err(());
            }
            collect_locals_expr(object, locals, mode)
        }
        CoreExprKind::IndexGet { object, index, .. } => {
            if !mode.allows_objects() {
                return Err(());
            }
            collect_locals_expr(object, locals, mode)?;
            collect_locals_expr(index, locals, mode)
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_locals_expr(cond, locals, mode)?;
            collect_locals_expr(then_expr, locals, mode)?;
            collect_locals_expr(else_expr, locals, mode)
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            for stmt in stmts {
                collect_locals_stmt(stmt, locals, mode)?;
            }
            collect_locals_expr(tail, locals, mode)
        }
        _ => Err(()),
    }
}
