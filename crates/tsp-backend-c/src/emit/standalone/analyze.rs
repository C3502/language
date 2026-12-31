//! Entry point and constraint solving for the standalone backend.
//!
//! The standalone backend accepts programs that can be represented with plain
//! C values and no TSP runtime.  `analyze` decides eligibility and produces a
//! closed [`Solution`]; returning `None` always selects the runtime-backed
//! emitter instead.

use std::collections::HashMap;

use tsp_ir::{CoreConst, CoreExprKind, CoreProgram, ModuleInitItem};

use super::super::scalar::{
    collect_locals_expr, collect_locals_function, collect_locals_stmt, LocalsMode,
};
use super::constraints::Constraints;
use super::types::{return_key, ClassInfo, FieldInfo, Owners, Signature, Solution, ValueKind};
use super::validate::{
    function_has_return, global_initialization_is_ordered, validate_constructor_initialization,
    validate_program,
};

pub(crate) fn analyze(program: &CoreProgram) -> Option<(tsp_ir::BackendPlan, Owners, Solution)> {
    if !program.enums.is_empty() {
        return None;
    }
    let plan = program.backend_plan();
    if !plan.closure_functions.is_empty() {
        return None;
    }
    if plan
        .module_order
        .iter()
        .any(|&index| plan.module(index).is_none())
    {
        return None;
    }
    let owners = validate_program(program, &plan)?;
    for global in &program.globals {
        global.init.as_ref()?;
    }

    let mut constraints = Constraints::new();
    for global in &program.globals {
        constraints.global_types.insert(global.id, global.ty);
    }

    // Class field defaults participate in scalar type inference.
    for class in &program.classes {
        for field in &class.fields {
            if let Some(default) = &field.default {
                constraints
                    .constrain_expr(default, &HashMap::new(), Some(class.id), program, &owners)
                    .ok()?;
                constraints.unify(field.ty, default.ty).ok()?;
            }
        }
    }

    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        let owner = owners.owner.get(&function.id).copied();
        let is_constructor = owner.is_some_and(|class| {
            program
                .class(class)
                .is_some_and(|class| class.constructors.contains(&function.id))
        });
        let mut locals = function
            .params
            .iter()
            .map(|param| (param.local, param.ty))
            .collect::<HashMap<_, _>>();
        collect_locals_function(function, &mut locals, LocalsMode::Standalone).ok()?;
        let result_ty = if is_constructor {
            None
        } else {
            Some(return_key(function, &owners))
        };
        for stmt in &function.body {
            constraints
                .constrain_stmt(
                    stmt,
                    &locals,
                    result_ty,
                    owner,
                    is_constructor,
                    program,
                    &owners,
                )
                .ok()?;
        }
        if let Some(result_ty) = result_ty {
            if !function_has_return(&function.body) {
                constraints.fix(result_ty, ValueKind::Void).ok()?;
            }
        }
    }

    for &index in &plan.module_order {
        let _ = program.modules.get(index)?;
        let module_plan = plan.module(index)?;
        let mut locals = HashMap::new();
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { global, .. } => {
                    let init = program.global(*global)?.init.as_ref()?;
                    collect_locals_expr(init, &mut locals, LocalsMode::Standalone).ok()?;
                }
                ModuleInitItem::Stmt { stmt, .. } => {
                    collect_locals_stmt(stmt, &mut locals, LocalsMode::Standalone).ok()?;
                }
                ModuleInitItem::Class { .. } => return None,
            }
        }
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { global, .. } => {
                    let global = program.global(*global)?;
                    let init = global.init.as_ref()?;
                    constraints
                        .constrain_expr(init, &locals, None, program, &owners)
                        .ok()?;
                    constraints.unify(global.ty, init.ty).ok()?;
                }
                ModuleInitItem::Stmt { stmt, .. } => {
                    constraints
                        .constrain_stmt(stmt, &locals, None, None, false, program, &owners)
                        .ok()?;
                }
                ModuleInitItem::Class { .. } => return None,
            }
        }
    }

    constraints.resolve(program, &owners).ok()?;

    let mut signatures = HashMap::new();
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        let owner = owners.owner.get(&function.id).copied();
        let is_constructor = owner.is_some_and(|class| {
            program
                .class(class)
                .is_some_and(|class| class.constructors.contains(&function.id))
        });
        let params = function
            .params
            .iter()
            .map(|param| constraints.kind(param.ty))
            .collect::<Option<Vec<_>>>()?;
        if params.iter().any(|kind| !kind.parameter_allowed()) {
            return None;
        }
        let result = if is_constructor {
            ValueKind::Class(owner?)
        } else {
            constraints.kind(return_key(function, &owners))?
        };
        if !result.return_allowed() {
            return None;
        }
        signatures.insert(function.id, Signature { params, result });
    }

    let mut globals = HashMap::new();
    for global in &program.globals {
        let kind = constraints.kind(global.ty)?;
        if !matches!(
            kind,
            ValueKind::Int
                | ValueKind::Float
                | ValueKind::Bool
                | ValueKind::String
                | ValueKind::Class(_)
        ) {
            return None;
        }
        globals.insert(global.id, kind);
    }

    let mut classes = HashMap::new();
    for class in &program.classes {
        let mut fields = Vec::with_capacity(class.fields.len());
        for field in &class.fields {
            let kind = constraints.kind(field.ty)?;
            if !kind.field_allowed() {
                return None;
            }
            if matches!(kind, ValueKind::String) {
                if let Some(default) = &field.default {
                    if !matches!(default.kind, CoreExprKind::Const(CoreConst::String(_))) {
                        return None;
                    }
                }
            }
            fields.push(FieldInfo {
                name: field.name.clone(),
                kind,
            });
        }
        let mut methods = HashMap::new();
        for method in &class.methods {
            if methods.insert(method.name.clone(), method.func).is_some() {
                return None;
            }
        }
        let constructor = class.constructors.first().copied();
        validate_constructor_initialization(class, constructor, program, &fields)?;
        classes.insert(class.id, ClassInfo { fields, methods });
    }

    let solution = Solution {
        types: constraints.finish(),
        signatures,
        globals,
        classes,
    };
    if !global_initialization_is_ordered(program, &plan)? {
        return None;
    }
    Some((plan, owners, solution))
}
