//! Declaration-level emission: function definitions, class initializers,
//! module initializers, forward declarations, and the program entry point.

use std::collections::HashSet;

use tsp_ir::{ClassId, CoreClass, CoreFunction, CoreModule, CoreProgram};

use super::facts::{
    collect_mutable_captures_in_expr, collect_mutable_captures_in_stmts, constructor_calls_super,
    locals_of_function, visit_expr, visit_stmts, GlobalAssignCollector, LocalCollector,
};
use super::{CEmitter, FuncRole};

pub(crate) fn arity_bounds(func: &CoreFunction) -> (u32, u32) {
    let mut min_args = 0u32;
    let mut variadic = false;
    for param in &func.params {
        if param.is_rest {
            variadic = true;
        } else if param.default.is_none() {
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
    if func.is_generator {
        return super::generator::emit_generator_function(emitter, func);
    }
    let role = emitter.role_of(func);
    let locals = locals_of_function(func);
    let mut boxed = HashSet::new();
    for capture in &func.captures {
        if capture.mutable {
            boxed.insert(capture.local);
        }
    }
    let program = emitter.program;
    for param in &func.params {
        if let Some(default) = &param.default {
            collect_mutable_captures_in_expr(program, default, &mut boxed);
        }
    }
    collect_mutable_captures_in_stmts(program, &func.body, &mut boxed);
    let capture_locals = func.captures.iter().map(|capture| capture.local).collect();
    emitter.begin_function(locals, boxed, capture_locals, role, None);
    if let Some(receiver) = func.lexical_receiver {
        let slot = emitter.alloc_temp();
        emitter.line(&format!(
            "slots[{slot}] = closure->captures[{}];",
            func.captures.len()
        ));
        emitter.self_override = Some(format!("slots[{slot}]"));
        emitter.current_class = Some(receiver.class);
        emitter.current_is_static = receiver.is_static;
    }
    emitter.current_is_async = func.is_async;
    if let FuncRole::Constructor(class) = role {
        if !constructor_calls_super(func) {
            emitter.emit_constructor_implicit_init(class);
        }
    }

    for (index, capture) in func.captures.iter().enumerate() {
        emitter.line(&format!(
            "if (closure != NULL) {{ slots[{}] = closure->captures[{index}]; }}",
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

pub(crate) fn emit_class_init(emitter: &mut CEmitter, class: &CoreClass) -> String {
    let static_fields = class
        .fields
        .iter()
        .filter(|field| field.is_static)
        .enumerate()
        .map(|(index, field)| (index as u32, field))
        .collect::<Vec<_>>();
    let mut locals = 0usize;
    {
        let mut collector = LocalCollector { max: &mut locals };
        for (_, field) in &static_fields {
            if let Some(default) = &field.default {
                visit_expr(default, &mut collector);
            }
        }
        for block in &class.static_blocks {
            visit_stmts(block, &mut collector);
        }
    }
    let mut boxed = HashSet::new();
    for (_, field) in &static_fields {
        if let Some(default) = &field.default {
            collect_mutable_captures_in_expr(emitter.program, default, &mut boxed);
        }
    }
    for block in &class.static_blocks {
        collect_mutable_captures_in_stmts(emitter.program, block, &mut boxed);
    }
    emitter.begin_function(
        locals,
        boxed,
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
        emitter.line(&format!("tsp_static_{}[i] = tsp_undefined();", class.id.0));
        emitter.indent -= 1;
        emitter.line("}");
        for (index, field) in &static_fields {
            if let Some(default) = &field.default {
                let temp = emitter.alloc_temp();
                emitter.emit_expr(default, temp);
                emitter.line(&format!(
                    "tsp_static_{}[{index}] = slots[{temp}];",
                    class.id.0
                ));
            }
        }
    }
    for block in &class.static_blocks {
        for stmt in block {
            emitter.emit_stmt(stmt);
        }
    }
    let name = format!("tsp_init_class_{}", class.id.0);
    emitter.finish_function(&name)
}

pub(crate) fn emit_module_init(
    emitter: &mut CEmitter,
    module: &CoreModule,
    index: usize,
) -> String {
    let globals = emitter
        .program
        .globals
        .iter()
        .filter(|global| global.module == module.id)
        .cloned()
        .collect::<Vec<_>>();
    let mut assigned = HashSet::new();
    {
        let mut collector = GlobalAssignCollector {
            assigned: &mut assigned,
        };
        visit_stmts(&module.init_stmts, &mut collector);
    }
    let mut locals = 0usize;
    {
        let mut collector = LocalCollector { max: &mut locals };
        visit_stmts(&module.init_stmts, &mut collector);
    }
    let mut boxed = HashSet::new();
    collect_mutable_captures_in_stmts(emitter.program, &module.init_stmts, &mut boxed);
    emitter.begin_function(locals, boxed, HashSet::new(), FuncRole::Plain, None);
    for global in &globals {
        if assigned.contains(&global.id) {
            continue;
        }
        if let Some(init) = &global.init {
            let temp = emitter.alloc_temp();
            emitter.emit_expr(init, temp);
            emitter.line(&format!("tsp_globals[{}] = slots[{temp}];", global.id.0));
        }
    }
    for stmt in &module.init_stmts {
        emitter.emit_stmt(stmt);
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
            "TspValue {}(TspValue self, TspClosure *closure, uint32_t argc, TspValue *args);\n",
            emitter.func_c_name(func.id)
        ));
    }
    for class in &emitter.program.classes {
        out.push_str(&format!(
            "TspValue tsp_init_class_{}(TspValue self, TspClosure *closure, uint32_t argc, TspValue *args);\n",
            class.id.0
        ));
    }
    for index in 0..emitter.program.modules.len() {
        out.push_str(&format!(
            "TspValue tsp_init_module_{index}(TspValue self, TspClosure *closure, uint32_t argc, TspValue *args);\n"
        ));
    }
    out
}

fn class_init_order(classes: &[CoreClass]) -> Vec<ClassId> {
    fn visit(
        id: ClassId,
        classes: &[CoreClass],
        visiting: &mut HashSet<ClassId>,
        visited: &mut HashSet<ClassId>,
        ordered: &mut Vec<ClassId>,
    ) {
        if visited.contains(&id) || !visiting.insert(id) {
            return;
        }
        if let Some(class) = classes.get(id.0 as usize).filter(|class| class.id == id) {
            if let Some(base) = class.base {
                visit(base, classes, visiting, visited, ordered);
            }
        }
        visiting.remove(&id);
        visited.insert(id);
        ordered.push(id);
    }

    let mut ordered = Vec::new();
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for class in classes {
        visit(class.id, classes, &mut visiting, &mut visited, &mut ordered);
    }
    ordered
}

/// Computes module initialization order: imported modules before importers,
/// starting from the entry module, with a visited set to stay cycle-safe.
/// Mirrors `module_init_order` in the JavaScript backend.
fn module_init_order(program: &CoreProgram) -> Vec<usize> {
    fn visit(program: &CoreProgram, index: usize, visited: &mut [bool], ordered: &mut Vec<usize>) {
        if visited[index] {
            return;
        }
        visited[index] = true;
        let module = &program.modules[index];
        if !module.is_stdlib {
            for import in &module.imports {
                let Some(dependency) = &import.module else {
                    continue;
                };
                if let Some(dependency_index) = program
                    .modules
                    .iter()
                    .position(|candidate| &candidate.id == dependency)
                {
                    visit(program, dependency_index, visited, ordered);
                }
            }
        }
        ordered.push(index);
    }

    let mut ordered = Vec::new();
    let mut visited = vec![false; program.modules.len()];
    if let Some(entry) = program
        .modules
        .iter()
        .position(|module| module.id == program.entry)
    {
        visit(program, entry, &mut visited, &mut ordered);
    }
    for index in 0..program.modules.len() {
        visit(program, index, &mut visited, &mut ordered);
    }
    ordered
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
                "  for (size_t i = 0; i < {static_count}u; i++) {{\n    tsp_static_{}[i] = tsp_undefined();\n  }}\n",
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
    for id in class_init_order(&emitter.program.classes) {
        out.push_str(&format!(
            "  tsp_init_class_{}(tsp_undefined(), NULL, 0, NULL);\n",
            id.0
        ));
    }
    for index in module_init_order(emitter.program) {
        out.push_str(&format!(
            "  if (!tsp_error_pending()) {{\n    tsp_init_module_{index}(tsp_undefined(), NULL, 0, NULL);\n  }}\n"
        ));
    }
    out.push_str("  return tsp_finish_program();\n}\n");
    out
}
