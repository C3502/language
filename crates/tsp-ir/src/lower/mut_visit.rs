//! Mutable Core IR traversal used by post-lowering rewrite passes.
//!
//! Input: a mutable statement or expression tree plus a callback.
//! Output: every expression node visited exactly once in post-order (children
//! before their parent), without cloning the tree.

use crate::ir::{
    CoreCapabilityArgument, CoreExpr, CoreExprKind, CoreStmt, CoreTarget, EffectCatchClause,
    EffectTry,
};

/// Applies `visit` to every expression inside `stmts`, children first.
pub(crate) fn walk_stmts_mut(stmts: &mut [CoreStmt], visit: &mut dyn FnMut(&mut CoreExpr)) {
    for stmt in stmts {
        walk_stmt_mut(stmt, visit);
    }
}

fn walk_stmt_mut(stmt: &mut CoreStmt, visit: &mut dyn FnMut(&mut CoreExpr)) {
    match stmt {
        CoreStmt::Let { init, .. } => {
            if let Some(init) = init {
                walk_expr_mut(init, visit);
            }
        }
        CoreStmt::Assign { target, value } => {
            match target {
                CoreTarget::Member { object, .. } => walk_expr_mut(object, visit),
                CoreTarget::Index { object, index } => {
                    walk_expr_mut(object, visit);
                    walk_expr_mut(index, visit);
                }
                CoreTarget::Local(_) | CoreTarget::Global(_) => {}
            }
            walk_expr_mut(value, visit);
        }
        CoreStmt::Expr(expr) | CoreStmt::Throw(expr) => walk_expr_mut(expr, visit),
        CoreStmt::Block(body) => walk_stmts_mut(body, visit),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk_expr_mut(cond, visit);
            walk_stmts_mut(then_branch, visit);
            walk_stmts_mut(else_branch, visit);
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if let Some(cond) = cond {
                walk_expr_mut(cond, visit);
            }
            walk_stmts_mut(body, visit);
            walk_stmts_mut(step, visit);
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => {}
        CoreStmt::Return(value) => {
            if let Some(value) = value {
                walk_expr_mut(value, visit);
            }
        }
        CoreStmt::Try {
            body,
            catch_body,
            finally_body,
            effect,
            ..
        } => {
            walk_stmts_mut(body, visit);
            walk_stmts_mut(catch_body, visit);
            walk_stmts_mut(finally_body, visit);
            if let Some(effect) = effect {
                walk_effect_try_mut(effect, visit);
            }
        }
    }
}

fn walk_effect_try_mut(effect: &mut EffectTry, visit: &mut dyn FnMut(&mut CoreExpr)) {
    walk_expr_mut(&mut effect.body, visit);
    for clause in &mut effect.clauses {
        match clause {
            EffectCatchClause::Effect {
                bindings,
                test,
                body,
                ..
            }
            | EffectCatchClause::Error {
                bindings,
                test,
                body,
            } => {
                walk_stmts_mut(bindings, visit);
                walk_expr_mut(test, visit);
                walk_stmts_mut(body, visit);
            }
        }
    }
}

fn walk_capabilities_mut(
    capabilities: &mut [CoreCapabilityArgument],
    visit: &mut dyn FnMut(&mut CoreExpr),
) {
    for capability in capabilities {
        walk_expr_mut(&mut capability.value, visit);
    }
}

/// Applies `visit` to `expr` and every nested expression, children first.
pub(crate) fn walk_expr_mut(expr: &mut CoreExpr, visit: &mut dyn FnMut(&mut CoreExpr)) {
    match &mut expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Local(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. }
        | CoreExprKind::Capability { .. } => {}
        CoreExprKind::Unary { operand, .. }
        | CoreExprKind::Spread { value: operand, .. }
        | CoreExprKind::EnumTag(operand)
        | CoreExprKind::InstanceOf { value: operand, .. }
        | CoreExprKind::CheckedCast { value: operand, .. }
        | CoreExprKind::Await(operand)
        | CoreExprKind::IsArray(operand) => walk_expr_mut(operand, visit),
        CoreExprKind::EnumField { value, .. } | CoreExprKind::MemberGet { object: value, .. } => {
            walk_expr_mut(value, visit)
        }
        CoreExprKind::Binary { left, right, .. } => {
            walk_expr_mut(left, visit);
            walk_expr_mut(right, visit);
        }
        CoreExprKind::Call { callee, args } | CoreExprKind::CallEffect { callee, args, .. } => {
            walk_expr_mut(callee, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
        }
        CoreExprKind::CallCap {
            callee,
            args,
            capabilities,
        } => {
            walk_expr_mut(callee, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
            walk_capabilities_mut(capabilities, visit);
        }
        CoreExprKind::PerformEffect { args, .. } => {
            for arg in args {
                walk_expr_mut(arg, visit);
            }
        }
        CoreExprKind::ResumeEffect { value, .. } => walk_expr_mut(value, visit),
        CoreExprKind::EffectControlValue { value } => {
            if let Some(value) = value {
                walk_expr_mut(value, visit);
            }
        }
        CoreExprKind::NewValue { callee, args, .. } => {
            walk_expr_mut(callee, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
        }
        CoreExprKind::NewValueCap {
            callee,
            args,
            capabilities,
            ..
        } => {
            walk_expr_mut(callee, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
            walk_capabilities_mut(capabilities, visit);
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            walk_expr_mut(object, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
        }
        CoreExprKind::CallMethodCap {
            object,
            args,
            capabilities,
            ..
        } => {
            walk_expr_mut(object, visit);
            for arg in args {
                walk_expr_mut(arg, visit);
            }
            walk_capabilities_mut(capabilities, visit);
        }
        CoreExprKind::New { args, .. } => {
            for arg in args {
                walk_expr_mut(arg, visit);
            }
        }
        CoreExprKind::NewCap {
            args, capabilities, ..
        } => {
            for arg in args {
                walk_expr_mut(arg, visit);
            }
            walk_capabilities_mut(capabilities, visit);
        }
        CoreExprKind::MethodGroup { object, .. } => walk_expr_mut(object, visit),
        CoreExprKind::IndexGet { object, index, .. } => {
            walk_expr_mut(object, visit);
            walk_expr_mut(index, visit);
        }
        CoreExprKind::MakeArray(elements) => {
            for element in elements {
                walk_expr_mut(element, visit);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                walk_expr_mut(element, visit);
            }
        }
        CoreExprKind::MakeClosure { .. } => {}
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                walk_expr_mut(item, visit);
            }
        }
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                walk_expr_mut(value, visit);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            walk_expr_mut(cond, visit);
            walk_expr_mut(then_expr, visit);
            walk_expr_mut(else_expr, visit);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            walk_stmts_mut(stmts, visit);
            walk_expr_mut(tail, visit);
        }
    }
    visit(expr);
}
