//! Subset validation for the standalone backend.
//!
//! Rejects programs whose shape is outside the zero-runtime subset, verifies
//! that pod-class constructors assign every field, and checks the evaluation
//! order of module initializers.

use std::collections::{HashMap, HashSet};

use tsp_ir::{
    CoreClass, CoreConst, CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget, FuncId,
    GlobalId, ModuleInitItem,
};

use super::types::{FieldInfo, Owners};

pub(crate) fn validate_program(
    program: &CoreProgram,
    plan: &tsp_ir::BackendPlan,
) -> Option<Owners> {
    let mut owners = Owners {
        owner: HashMap::new(),
        class_methods: HashMap::new(),
    };
    let mut seen_methods = HashSet::new();
    for class in &program.classes {
        if class.base.is_some()
            || !class.interfaces.is_empty()
            || !class.default_methods.is_empty()
            || !class.method_aliases.is_empty()
            || !class.static_blocks.is_empty()
            || class.fields.iter().any(|field| field.is_static)
            || class.constructors.len() > 1
        {
            return None;
        }
        for ctor in &class.constructors {
            if owners.owner.insert(*ctor, class.id).is_some() {
                return None;
            }
        }
        for method in &class.methods {
            if method.is_static
                || method.is_abstract
                || method.name.starts_with("get_")
                || method.name.starts_with("set_")
                || method.dispatch_name != method.name
            {
                return None;
            }
            if owners.owner.insert(method.func, class.id).is_some()
                || !seen_methods.insert((class.id, method.name.clone()))
            {
                return None;
            }
            owners
                .class_methods
                .insert((class.id, method.name.clone()), method.func);
        }
    }
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        if function.is_async
            || function.is_generator
            || !function.captures.is_empty()
            || function.lexical_receiver.is_some()
            || function.calls_super
            || function
                .params
                .iter()
                .any(|param| param.is_optional || param.is_rest || param.default.is_some())
        {
            return None;
        }
        if !body_is_supported(&function.body) {
            return None;
        }
    }
    for class in &program.classes {
        for field in &class.fields {
            if let Some(default) = &field.default {
                if !expr_is_supported(default) {
                    return None;
                }
            }
        }
    }
    for &index in &plan.module_order {
        let _ = program.modules.get(index)?;
        let module_plan = plan.module(index)?;
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { .. } => {}
                ModuleInitItem::Stmt { stmt, .. } => {
                    if !stmt_is_supported(stmt) {
                        return None;
                    }
                }
                ModuleInitItem::Class { .. } => return None,
            }
        }
    }
    Some(owners)
}

pub(crate) fn body_is_supported(body: &[CoreStmt]) -> bool {
    body.iter().all(stmt_is_supported)
}

pub(crate) fn stmt_is_supported(stmt: &CoreStmt) -> bool {
    match stmt {
        CoreStmt::Let { init, .. } => init.as_ref().is_some_and(expr_is_supported),
        CoreStmt::Assign { target, value } => {
            expr_is_supported(value)
                && match target {
                    CoreTarget::Local(_) | CoreTarget::Global(_) => true,
                    CoreTarget::Member { object, .. } => expr_is_supported(object),
                    CoreTarget::Index { object, index } => {
                        expr_is_supported(object) && expr_is_supported(index)
                    }
                }
        }
        CoreStmt::Expr(expr) => expr_is_supported(expr),
        CoreStmt::Block(stmts) => body_is_supported(stmts),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            expr_is_supported(cond)
                && body_is_supported(then_branch)
                && body_is_supported(else_branch)
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            cond.as_ref().is_none_or(expr_is_supported)
                && body_is_supported(body)
                && body_is_supported(step)
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => true,
        CoreStmt::Return(value) => value.as_ref().is_none_or(expr_is_supported),
        CoreStmt::Try { .. } | CoreStmt::Throw(_) => false,
    }
}

pub(crate) fn expr_is_supported(expr: &CoreExpr) -> bool {
    match &expr.kind {
        CoreExprKind::Const(value) => !matches!(value, CoreConst::Null | CoreConst::RegExp { .. }),
        CoreExprKind::Local(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::This
        | CoreExprKind::StdBuiltin { .. } => true,
        CoreExprKind::Unary { operand, .. } => expr_is_supported(operand),
        CoreExprKind::Binary { left, right, .. } => {
            expr_is_supported(left) && expr_is_supported(right)
        }
        CoreExprKind::Call { callee, args } => {
            matches!(callee.kind, CoreExprKind::FuncRef(_))
                && args.iter().all(|arg| {
                    !matches!(arg.kind, CoreExprKind::Spread { .. }) && expr_is_supported(arg)
                })
        }
        CoreExprKind::CallMethod {
            object,
            optional: false,
            args,
            ..
        } => expr_is_supported(object) && args.iter().all(expr_is_supported),
        CoreExprKind::New { args, is_super, .. } => !is_super && args.iter().all(expr_is_supported),
        CoreExprKind::MakeArray(args) => args.iter().all(expr_is_supported),
        CoreExprKind::MemberGet {
            object,
            optional: false,
            ..
        } => expr_is_supported(object),
        CoreExprKind::IndexGet {
            object,
            index,
            optional: false,
        } => expr_is_supported(object) && expr_is_supported(index),
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            expr_is_supported(cond) && expr_is_supported(then_expr) && expr_is_supported(else_expr)
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            body_is_supported(stmts) && expr_is_supported(tail)
        }
        _ => false,
    }
}

pub(crate) fn validate_constructor_initialization(
    class: &CoreClass,
    constructor: Option<FuncId>,
    program: &CoreProgram,
    _fields: &[FieldInfo],
) -> Option<()> {
    let mut initialized = class
        .fields
        .iter()
        .filter(|field| field.default.is_some())
        .map(|field| field.name.clone())
        .collect::<HashSet<_>>();
    if let Some(constructor) = constructor {
        let function = program.function(constructor)?;
        check_constructor_stmts(&function.body, class, &mut initialized)?;
    }
    if class
        .fields
        .iter()
        .any(|field| !initialized.contains(&field.name))
    {
        return None;
    }
    Some(())
}

pub(crate) fn all_constructor_fields_initialized(
    class: &CoreClass,
    initialized: &HashSet<String>,
) -> bool {
    class
        .fields
        .iter()
        .all(|field| initialized.contains(&field.name))
}

pub(crate) fn check_constructor_stmts(
    stmts: &[CoreStmt],
    class: &CoreClass,
    initialized: &mut HashSet<String>,
) -> Option<()> {
    for stmt in stmts {
        check_constructor_stmt(stmt, class, initialized)?;
    }
    Some(())
}

pub(crate) fn check_constructor_stmt(
    stmt: &CoreStmt,
    class: &CoreClass,
    initialized: &mut HashSet<String>,
) -> Option<()> {
    match stmt {
        CoreStmt::Let { init, .. } => {
            if let Some(init) = init {
                check_constructor_expr(init, class, initialized)?;
            }
            Some(())
        }
        CoreStmt::Assign { target, value } => {
            check_constructor_expr(value, class, initialized)?;
            match target {
                CoreTarget::Member { object, member }
                    if matches!(object.kind, CoreExprKind::This) =>
                {
                    if !class.fields.iter().any(|field| field.name == *member) {
                        return None;
                    }
                    initialized.insert(member.clone());
                    Some(())
                }
                CoreTarget::Member { object, .. } => {
                    check_constructor_expr(object, class, initialized)
                }
                CoreTarget::Index { object, index } => {
                    check_constructor_expr(object, class, initialized)?;
                    check_constructor_expr(index, class, initialized)
                }
                CoreTarget::Local(_) | CoreTarget::Global(_) => Some(()),
            }
        }
        CoreStmt::Expr(expr) => check_constructor_expr(expr, class, initialized),
        CoreStmt::Block(stmts) => check_constructor_stmts(stmts, class, initialized),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            if !all_constructor_fields_initialized(class, initialized) {
                return None;
            }
            check_constructor_expr(cond, class, initialized)?;
            check_constructor_stmts(then_branch, class, initialized)?;
            check_constructor_stmts(else_branch, class, initialized)
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if !all_constructor_fields_initialized(class, initialized) {
                return None;
            }
            if let Some(cond) = cond {
                check_constructor_expr(cond, class, initialized)?;
            }
            check_constructor_stmts(body, class, initialized)?;
            check_constructor_stmts(step, class, initialized)
        }
        CoreStmt::Return(value) => {
            if let Some(value) = value {
                check_constructor_expr(value, class, initialized)?;
            }
            Some(())
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) | CoreStmt::Trap { .. } => Some(()),
        CoreStmt::Try { .. } | CoreStmt::Throw(_) => None,
    }
}

pub(crate) fn check_constructor_expr(
    expr: &CoreExpr,
    class: &CoreClass,
    initialized: &mut HashSet<String>,
) -> Option<()> {
    match &expr.kind {
        CoreExprKind::MemberGet { object, member, .. } => {
            if matches!(object.kind, CoreExprKind::This) && !initialized.contains(member) {
                return None;
            }
            check_constructor_expr(object, class, initialized)
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            if matches!(object.kind, CoreExprKind::This) {
                return None;
            }
            check_constructor_expr(object, class, initialized)?;
            for arg in args {
                check_constructor_expr(arg, class, initialized)?;
            }
            Some(())
        }
        CoreExprKind::Unary { operand, .. } => check_constructor_expr(operand, class, initialized),
        CoreExprKind::Binary { left, right, .. } => {
            check_constructor_expr(left, class, initialized)?;
            check_constructor_expr(right, class, initialized)
        }
        CoreExprKind::Call { callee, args } => {
            check_constructor_expr(callee, class, initialized)?;
            for arg in args {
                check_constructor_expr(arg, class, initialized)?;
            }
            Some(())
        }
        CoreExprKind::New { args, .. } | CoreExprKind::MakeArray(args) => {
            for arg in args {
                check_constructor_expr(arg, class, initialized)?;
            }
            Some(())
        }
        CoreExprKind::IndexGet { object, index, .. } => {
            check_constructor_expr(object, class, initialized)?;
            check_constructor_expr(index, class, initialized)
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            check_constructor_expr(cond, class, initialized)?;
            check_constructor_expr(then_expr, class, initialized)?;
            check_constructor_expr(else_expr, class, initialized)
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            check_constructor_stmts(stmts, class, initialized)?;
            check_constructor_expr(tail, class, initialized)
        }
        _ => Some(()),
    }
}

pub(crate) fn function_has_return(stmts: &[CoreStmt]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        CoreStmt::Return(_) => true,
        CoreStmt::Block(stmts) => function_has_return(stmts),
        CoreStmt::If {
            then_branch,
            else_branch,
            ..
        } => function_has_return(then_branch) || function_has_return(else_branch),
        CoreStmt::Loop { body, step, .. } => function_has_return(body) || function_has_return(step),
        _ => false,
    })
}

pub(crate) fn global_initialization_is_ordered(
    program: &CoreProgram,
    plan: &tsp_ir::BackendPlan,
) -> Option<bool> {
    let mut initialized = HashSet::new();
    for &index in &plan.module_order {
        let module_plan = plan.module(index)?;
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { global, .. } => {
                    let init = program.global(*global)?.init.as_ref()?;
                    if expr_needs_uninitialized(init, &initialized, program)? {
                        return Some(false);
                    }
                    initialized.insert(*global);
                }
                ModuleInitItem::Stmt { stmt, .. } => {
                    if stmt_needs_uninitialized(stmt, &initialized, program)? {
                        return Some(false);
                    }
                }
                ModuleInitItem::Class { .. } => return Some(false),
            }
        }
    }
    Some(initialized.len() == program.globals.len())
}

pub(crate) fn expr_needs_uninitialized(
    expr: &CoreExpr,
    initialized: &HashSet<GlobalId>,
    program: &CoreProgram,
) -> Option<bool> {
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Local(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::This
        | CoreExprKind::StdBuiltin { .. } => Some(false),
        CoreExprKind::Global(global) => Some(!initialized.contains(global)),
        CoreExprKind::Unary { operand, .. } => {
            expr_needs_uninitialized(operand, initialized, program)
        }
        CoreExprKind::Binary { left, right, .. } => {
            if expr_needs_uninitialized(left, initialized, program)? {
                return Some(true);
            }
            expr_needs_uninitialized(right, initialized, program)
        }
        CoreExprKind::Call { callee, args } => {
            if !matches!(callee.kind, CoreExprKind::FuncRef(_)) {
                return None;
            }
            if initialized.len() != program.globals.len() {
                return Some(true);
            }
            for arg in args {
                if expr_needs_uninitialized(arg, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            if !matches!(object.kind, CoreExprKind::StdBuiltin { .. })
                && expr_needs_uninitialized(object, initialized, program)?
            {
                return Some(true);
            }
            for arg in args {
                if expr_needs_uninitialized(arg, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreExprKind::New { args, .. } | CoreExprKind::MakeArray(args) => {
            for arg in args {
                if expr_needs_uninitialized(arg, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreExprKind::MemberGet { object, .. } => {
            expr_needs_uninitialized(object, initialized, program)
        }
        CoreExprKind::IndexGet { object, index, .. } => {
            if expr_needs_uninitialized(object, initialized, program)? {
                return Some(true);
            }
            expr_needs_uninitialized(index, initialized, program)
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            if expr_needs_uninitialized(cond, initialized, program)? {
                return Some(true);
            }
            if expr_needs_uninitialized(then_expr, initialized, program)? {
                return Some(true);
            }
            expr_needs_uninitialized(else_expr, initialized, program)
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            for stmt in stmts {
                if stmt_needs_uninitialized(stmt, initialized, program)? {
                    return Some(true);
                }
            }
            expr_needs_uninitialized(tail, initialized, program)
        }
        _ => None,
    }
}

pub(crate) fn stmt_needs_uninitialized(
    stmt: &CoreStmt,
    initialized: &HashSet<GlobalId>,
    program: &CoreProgram,
) -> Option<bool> {
    match stmt {
        CoreStmt::Let { init, .. } => init.as_ref().map_or(Some(false), |init| {
            expr_needs_uninitialized(init, initialized, program)
        }),
        CoreStmt::Assign { target, value } => {
            if expr_needs_uninitialized(value, initialized, program)? {
                return Some(true);
            }
            match target {
                CoreTarget::Global(global) => Some(!initialized.contains(global)),
                CoreTarget::Local(_) => Some(false),
                CoreTarget::Member { object, .. } => {
                    expr_needs_uninitialized(object, initialized, program)
                }
                CoreTarget::Index { object, index } => {
                    if expr_needs_uninitialized(object, initialized, program)? {
                        return Some(true);
                    }
                    expr_needs_uninitialized(index, initialized, program)
                }
            }
        }
        CoreStmt::Expr(expr) => expr_needs_uninitialized(expr, initialized, program),
        CoreStmt::Block(stmts) => {
            for stmt in stmts {
                if stmt_needs_uninitialized(stmt, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            if expr_needs_uninitialized(cond, initialized, program)? {
                return Some(true);
            }
            for stmt in then_branch.iter().chain(else_branch) {
                if stmt_needs_uninitialized(stmt, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if let Some(cond) = cond {
                if expr_needs_uninitialized(cond, initialized, program)? {
                    return Some(true);
                }
            }
            for stmt in body.iter().chain(step) {
                if stmt_needs_uninitialized(stmt, initialized, program)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) => Some(false),
        CoreStmt::Return(value) => value.as_ref().map_or(Some(false), |value| {
            expr_needs_uninitialized(value, initialized, program)
        }),
        CoreStmt::Try { .. } | CoreStmt::Throw(_) | CoreStmt::Trap { .. } => None,
    }
}
