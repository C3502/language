//! Declaration-level emission: function definitions, class initializers,
//! module initializers, forward declarations, and the program entry point.

use std::collections::HashSet;

use super::{CEmitter, FuncRole};
use tsp_ir::{CoreClass, CoreFunction, CoreModule, ModuleInitItem, StaticInitItem};

pub(crate) fn arity_bounds(func: &CoreFunction) -> (u32, u32) {
    let mut min_args = 0u32;
    let mut variadic = false;
    for param in &func.params {
        if param.is_rest {
            variadic = true;
        } else if !param.is_optional && param.default.is_none() {
            min_args += 1;
        }
    }
    let max_args = if variadic {
        u32::MAX
    } else {
        func.params.len() as u32
    };
    (min_args, max_args)
}

pub(crate) fn emit_function(emitter: &mut CEmitter, func: &CoreFunction) -> String {
    if func.is_async && func.is_generator {
        return super::async_gen::emit_async_generator_function(emitter, func);
    }
    if func.is_generator {
        return super::generator::emit_generator_function(emitter, func);
    }
    if func.is_async {
        return super::async_fn::emit_async_function(emitter, func);
    }
    if let Some(code) = super::fast::emit_function(emitter, func) {
        return code;
    }
    let role = emitter.role_of(func);
    let facts = emitter.plan.function(func.id).cloned().unwrap_or_default();
    let capture_locals = func.captures.iter().map(|capture| capture.local).collect();
    emitter.begin_function(facts.locals, facts.boxed_locals, capture_locals, role, None);
    if let Some(receiver) = func.lexical_receiver {
        let slot = emitter.alloc_temp();
        emitter.line(&format!(
            "slots[{slot}] = tsp_closure_capture(closure, {});",
            func.captures.len()
        ));
        emitter.self_override = Some(format!("slots[{slot}]"));
        emitter.current_class = Some(receiver.class);
        emitter.current_is_static = receiver.is_static;
    }
    emitter.current_is_async = func.is_async;
    if let FuncRole::Constructor(class) = role {
        if !func.calls_super {
            emitter.emit_constructor_implicit_init(class);
        }
    }

    for (index, capture) in func.captures.iter().enumerate() {
        emitter.line(&format!(
            "if (closure.tag == TSP_VAL_OBJ) {{ slots[{}] = tsp_closure_capture(closure, {index}); }}",
            capture.local.0
        ));
    }

    for (index, param) in func.params.iter().enumerate() {
        let local = param.local.0;
        let index = index as u32;
        if param.is_rest {
            emitter.line(&format!("if (argc > {index}u) {{"));
            emitter.indent += 1;
            emitter.line(&format!(
                "slots[{local}] = tsp_array_new(argc - {index}u, args + {index});"
            ));
            emitter.indent -= 1;
            emitter.line("} else {");
            emitter.indent += 1;
            emitter.line(&format!("slots[{local}] = tsp_array_new(0, NULL);"));
            emitter.indent -= 1;
            emitter.line("}");
        } else if let Some(default) = &param.default {
            emitter.line(&format!("if (argc > {index}u) {{"));
            emitter.indent += 1;
            emitter.line(&format!("slots[{local}] = args[{index}];"));
            emitter.indent -= 1;
            emitter.line("} else {");
            emitter.indent += 1;
            let temp = emitter.alloc_temp();
            emitter.emit_expr(default, temp);
            emitter.line(&format!("slots[{local}] = slots[{temp}];"));
            emitter.indent -= 1;
            emitter.line("}");
        } else {
            emitter.line(&format!(
                "slots[{local}] = argc > {index}u ? args[{index}] : tsp_undefined();"
            ));
        }
        if emitter.boxed_locals.contains(&param.local) {
            emitter.line(&format!("slots[{local}] = tsp_box_new(slots[{local}]);"));
        }
    }

    for stmt in &func.body {
        emitter.emit_stmt(stmt);
    }

    let name = emitter.func_c_name(func.id);
    emitter.finish_function(&name)
}

/// Emits the class allocation/metadata phase.  Static initializers are emitted
/// as separate functions below and scheduled from the owning module initializer
/// so they can interleave with globals and top-level statements.
pub(crate) fn emit_class_init(emitter: &mut CEmitter, class: &CoreClass) -> String {
    let static_fields = class
        .fields
        .iter()
        .filter(|field| field.is_static)
        .enumerate()
        .map(|(index, field)| (index as u32, field))
        .collect::<Vec<_>>();
    emitter.begin_function(
        0,
        HashSet::new(),
        HashSet::new(),
        FuncRole::StaticMethod(class.id),
        Some(format!("tsp_class_values[{}]", class.id.0)),
    );
    emitter.line(&format!(
        "tsp_class_values[{}] = tsp_class_new(&tsp_class_meta_{});",
        class.id.0, class.id.0
    ));
    if !static_fields.is_empty() {
        emitter.line(&format!(
            "for (size_t i = 0; i < {}u; i++) {{",
            static_fields.len()
        ));
        emitter.indent += 1;
        emitter.line(&format!(
            "tsp_static_set(tsp_class_meta_{}.type_id, i, tsp_undefined());",
            class.id.0
        ));
        emitter.indent -= 1;
        emitter.line("}");
    }
    let name = format!("tsp_init_class_{}", class.id.0);
    emitter.finish_function(&name)
}

pub(crate) fn emit_class_static_initializer(
    emitter: &mut CEmitter,
    class: &CoreClass,
    ordinal: usize,
    initializer: &StaticInitItem,
) -> String {
    let facts = emitter
        .plan
        .class(class.id)
        .and_then(|plan| plan.static_initializer_facts.get(ordinal))
        .cloned()
        .unwrap_or_default();
    if facts.contains_await {
        return super::async_fn::emit_async_class_static_initializer(
            emitter,
            class,
            ordinal,
            initializer,
            &facts,
        );
    }
    emitter.begin_function(
        facts.locals,
        facts.boxed_locals,
        HashSet::new(),
        FuncRole::StaticMethod(class.id),
        Some(format!("tsp_class_values[{}]", class.id.0)),
    );
    match initializer {
        StaticInitItem::Field { index, default, .. } => {
            let temp = emitter.alloc_temp();
            emitter.emit_expr(default, temp);
            emitter.line(&format!(
                "tsp_static_set(tsp_class_meta_{}.type_id, {index}u, slots[{temp}]);",
                class.id.0
            ));
        }
        StaticInitItem::Block { stmts, .. } => {
            for stmt in stmts {
                emitter.emit_stmt(stmt);
            }
        }
    }
    emitter.finish_function(&format!("tsp_init_class_{}_static_{ordinal}", class.id.0))
}

pub(crate) fn emit_module_init(
    emitter: &mut CEmitter,
    module: &CoreModule,
    index: usize,
) -> String {
    let plan = emitter.plan.module(index).cloned().unwrap_or_default();
    if plan.facts.contains_await {
        return super::async_fn::emit_async_module_init(emitter, module, index);
    }
    emitter.begin_function(
        plan.facts.locals,
        plan.facts.boxed_locals,
        HashSet::new(),
        FuncRole::Plain,
        None,
    );
    for item in plan.init_items {
        match item {
            ModuleInitItem::Global { global, .. } => {
                let Some(global) = emitter.program.global(global) else {
                    continue;
                };
                let Some(init) = &global.init else { continue };
                let temp = emitter.alloc_temp();
                emitter.emit_expr(init, temp);
                emitter.line(&format!("tsp_globals[{}] = slots[{temp}];", global.id.0));
            }
            ModuleInitItem::Class {
                class_id, ordinal, ..
            } => {
                emitter.line(&format!(
                    "tsp_init_class_{}_static_{}(tsp_class_values[{}], tsp_undefined(), 0, NULL);",
                    class_id.0, ordinal, class_id.0
                ));
            }
            ModuleInitItem::Stmt { stmt, .. } => emitter.emit_stmt(stmt.as_ref()),
        }
    }
    let name = format!("tsp_init_module_{index}");
    emitter.finish_function(&name)
}

pub(crate) fn emit_forward_declarations(emitter: &CEmitter) -> String {
    let mut out = String::new();
    for func in &emitter.program.functions {
        if func.is_macro {
            continue;
        }
        out.push_str(&format!(
            "TspValue {}(TspValue self, TspValue closure, uint32_t argc, TspValue *args);\n",
            emitter.func_c_name(func.id)
        ));
    }
    for function in &emitter.program.functions {
        let Some(fast) = emitter.fast_functions.get(&function.id) else {
            continue;
        };
        let params = fast
            .signature
            .params
            .iter()
            .map(|kind| kind.c_type().unwrap_or("void").to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let params = if params.is_empty() {
            "void".to_string()
        } else {
            params
        };
        out.push_str(&format!(
            "static {} {}({});\n",
            fast.signature.result.c_type().unwrap_or("void"),
            fast.name,
            params
        ));
    }
    for class in &emitter.program.classes {
        out.push_str(&format!(
            "TspValue tsp_init_class_{}(TspValue self, TspValue closure, uint32_t argc, TspValue *args);\n",
            class.id.0
        ));
        let static_count = emitter
            .plan
            .class(class.id)
            .map_or(0, |plan| plan.static_initializers.len());
        for ordinal in 0..static_count {
            out.push_str(&format!(
                "TspValue tsp_init_class_{}_static_{}(TspValue self, TspValue closure, uint32_t argc, TspValue *args);\n",
                class.id.0, ordinal
            ));
        }
    }
    for index in 0..emitter.program.modules.len() {
        out.push_str(&format!(
            "TspValue tsp_init_module_{index}(TspValue self, TspValue closure, uint32_t argc, TspValue *args);\n"
        ));
    }
    out
}

pub(crate) fn emit_main(emitter: &CEmitter) -> String {
    let mut out = String::new();
    out.push_str("int main(int argc, char **argv) {\n");
    out.push_str("  tsp_init_program(argc, argv);\n");
    out.push_str("  tsp_gc_init();\n");

    let global_count = emitter.program.globals.len();
    if global_count > 0 {
        out.push_str(&format!(
            "  for (size_t i = 0; i < {global_count}u; i++) {{\n    tsp_globals[i] = tsp_undefined();\n  }}\n"
        ));
    }
    let class_count = emitter.program.classes.len();
    if class_count > 0 {
        out.push_str(&format!(
            "  for (size_t i = 0; i < {class_count}u; i++) {{\n    tsp_class_values[i] = tsp_undefined();\n  }}\n"
        ));
    }
    for class in &emitter.program.classes {
        let static_count = class.fields.iter().filter(|field| field.is_static).count();
        if static_count > 0 {
            out.push_str(&format!(
                "  for (size_t i = 0; i < {static_count}u; i++) {{\n    tsp_static_set(tsp_class_meta_{}.type_id, i, tsp_undefined());\n  }}\n",
                class.id.0
            ));
        }
    }

    if global_count > 0 {
        out.push_str(&format!(
            "  tsp_gc_add_root(tsp_globals, {global_count}u);\n"
        ));
    }
    if class_count > 0 {
        out.push_str(&format!(
            "  tsp_gc_add_root(tsp_class_values, {class_count}u);\n"
        ));
    }
    for class in &emitter.program.classes {
        let static_count = class.fields.iter().filter(|field| field.is_static).count();
        if static_count > 0 {
            out.push_str(&format!(
                "  tsp_gc_add_root(tsp_static_{}, {static_count}u);\n",
                class.id.0
            ));
        }
    }

    for class in &emitter.program.classes {
        out.push_str(&format!(
            "  tsp_register_class_meta(&tsp_class_meta_{});\n",
            class.id.0
        ));
    }
    for id in &emitter.plan.class_order {
        out.push_str(&format!(
            "  tsp_init_class_{}(tsp_undefined(), tsp_undefined(), 0, NULL);\n",
            id.0
        ));
    }
    for index in &emitter.plan.module_order {
        let has_await = emitter
            .plan
            .module(*index)
            .is_some_and(|module| module.facts.contains_await);
        if has_await {
            out.push_str(&format!(
                "  if (!tsp_error_pending()) {{\n    TspValue tsp_module_result_{index} = tsp_init_module_{index}(tsp_undefined(), tsp_undefined(), 0, NULL);\n    if (!tsp_error_pending()) {{\n      (void)tsp_await(tsp_module_result_{index});\n    }}\n  }}\n"
            ));
        } else {
            out.push_str(&format!(
                "  if (!tsp_error_pending()) {{\n    tsp_init_module_{index}(tsp_undefined(), tsp_undefined(), 0, NULL);\n  }}\n"
            ));
        }
    }
    out.push_str("  return tsp_finish_program();\n}\n");
    out
}
