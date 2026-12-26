//! Traversal helpers shared by JS emission and feature analysis.

use std::collections::HashSet;
use tsp_ir::{ClassId, CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget, FuncId};

/// Collects every `FuncId` that is created inline through `MakeClosure`.
pub(crate) fn collect_closures(program: &CoreProgram) -> HashSet<FuncId> {
    let mut closures = HashSet::new();
    let mut visit = |expr: &CoreExpr| {
        if let CoreExprKind::MakeClosure { func, .. } = &expr.kind {
            closures.insert(*func);
        }
    };
    visit_program_exprs(program, &mut visit);
    closures
}

/// Walks all emitted bodies and initializers (including closure defaults).
pub(super) fn visit_program_exprs(program: &CoreProgram, visit: &mut dyn FnMut(&CoreExpr)) {
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        for param in &function.params {
            if let Some(default) = &param.default {
                for_each_reachable_expr(default, visit);
            }
        }
        for_each_reachable_stmt(&function.body, visit);
    }
    for module in &program.modules {
        for_each_reachable_stmt(&module.init_stmts, visit);
    }
    for global in &program.globals {
        if let Some(init) = &global.init {
            for_each_reachable_expr(init, visit);
        }
    }
    for class in &program.classes {
        for field in &class.fields {
            if let Some(default) = &field.default {
                for_each_reachable_expr(default, visit);
            }
        }
        for block in &class.static_blocks {
            for_each_reachable_stmt(block, visit);
        }
    }
}

/// Returns whether a constructor body invokes an ancestor constructor through
/// `super(...)`, which the IR lowers to a `New` of an ancestor class.
pub(crate) fn constructor_calls_super(
    program: &CoreProgram,
    class_id: ClassId,
    stmts: &[CoreStmt],
) -> bool {
    let mut found = false;
    let mut visit = |expr: &CoreExpr| {
        if let CoreExprKind::New { class, .. } = &expr.kind {
            if is_ancestor_class(program, class_id, *class) {
                found = true;
            }
        }
    };
    for_each_reachable_stmt(stmts, &mut visit);
    found
}

pub(crate) fn is_ancestor_class(
    program: &CoreProgram,
    class_id: ClassId,
    candidate: ClassId,
) -> bool {
    let mut base = program.class(class_id).and_then(|class| class.base);
    while let Some(current) = base {
        if current == candidate {
            return true;
        }
        base = program.class(current).and_then(|class| class.base);
    }
    false
}

/// Returns whether an expression subtree contains an `Await` outside closures.
pub(super) fn expr_contains_await(expr: &CoreExpr) -> bool {
    let mut found = false;
    for_each_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether any statement expression contains an `Await`.
pub(super) fn stmts_contain_await(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    for_each_reachable_stmt(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether an expression subtree contains a `Yield` outside closures.
pub(super) fn expr_contains_yield(expr: &CoreExpr) -> bool {
    let mut found = false;
    for_each_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Returns whether any statement expression contains a `Yield`.
pub(super) fn stmts_contain_yield(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    for_each_reachable_stmt(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Visits every expression reachable from `expr` without entering closures.
fn for_each_reachable_expr(expr: &CoreExpr, visit: &mut dyn FnMut(&CoreExpr)) {
    visit(expr);
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Local(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. } => {}
        CoreExprKind::Unary { operand, .. } => for_each_reachable_expr(operand, visit),
        CoreExprKind::Binary { left, right, .. } => {
            for_each_reachable_expr(left, visit);
            for_each_reachable_expr(right, visit);
        }
        CoreExprKind::Call { callee, args } => {
            for_each_reachable_expr(callee, visit);
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            for_each_reachable_expr(object, visit);
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::New { args, .. } => {
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::MemberGet { object, .. } => for_each_reachable_expr(object, visit),
        CoreExprKind::IndexGet { object, index, .. } => {
            for_each_reachable_expr(object, visit);
            for_each_reachable_expr(index, visit);
        }
        CoreExprKind::MakeArray(elements) => {
            for element in elements {
                for_each_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                for_each_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeClosure { .. } => {}
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                for_each_reachable_expr(item, visit);
            }
        }
        CoreExprKind::EnumTag(value) => for_each_reachable_expr(value, visit),
        CoreExprKind::EnumField { value, .. } => for_each_reachable_expr(value, visit),
        CoreExprKind::InstanceOf { value, .. } | CoreExprKind::CheckedCast { value, .. } => {
            for_each_reachable_expr(value, visit);
        }
        CoreExprKind::Await(value) => for_each_reachable_expr(value, visit),
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                for_each_reachable_expr(value, visit);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            for_each_reachable_expr(cond, visit);
            for_each_reachable_expr(then_expr, visit);
            for_each_reachable_expr(else_expr, visit);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            for_each_reachable_stmt(stmts, visit);
            for_each_reachable_expr(tail, visit);
        }
    }
}

/// Visits every expression reachable from a statement list without entering
/// closures (closure bodies are separate `CoreFunction`s).
fn for_each_reachable_stmt(stmts: &[CoreStmt], visit: &mut dyn FnMut(&CoreExpr)) {
    for stmt in stmts {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    for_each_reachable_expr(init, visit);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(_) | CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => for_each_reachable_expr(object, visit),
                    CoreTarget::Index { object, index } => {
                        for_each_reachable_expr(object, visit);
                        for_each_reachable_expr(index, visit);
                    }
                }
                for_each_reachable_expr(value, visit);
            }
            CoreStmt::Expr(expr) => for_each_reachable_expr(expr, visit),
            CoreStmt::Block(inner) => for_each_reachable_stmt(inner, visit),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                for_each_reachable_expr(cond, visit);
                for_each_reachable_stmt(then_branch, visit);
                for_each_reachable_stmt(else_branch, visit);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    for_each_reachable_expr(cond, visit);
                }
                for_each_reachable_stmt(body, visit);
                for_each_reachable_stmt(step, visit);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                ..
            } => {
                for_each_reachable_stmt(body, visit);
                for_each_reachable_stmt(catch_body, visit);
                for_each_reachable_stmt(finally_body, visit);
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    for_each_reachable_expr(value, visit);
                }
            }
            CoreStmt::Trap { .. } => {}
        }
    }
}
