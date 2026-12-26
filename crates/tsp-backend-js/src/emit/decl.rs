//! Declaration emission: enums, constructors, free functions, classes,
//! globals, module initialization, and entry-module exports.
//!
//! Classes become real JavaScript classes: instance fields are initialized by
//! a runtime-invoked `__tsp_init_fields` function, constructors are hoisted
//! top-level functions attached through `__tsp_ctors`, and interface markers
//! are recorded on the prototype so `__tsp_is` can walk the chain.

use std::collections::HashSet;

use tsp_ir::ir::{ClassId, CoreClass, CoreEnum, CoreExpr, CoreFunction, FuncId};
use tsp_sema::SymbolId;

use super::names::{computed_member_key, const_to_js, is_identifier, js_string_literal};
use super::stmt::LocalScope;
use super::walk::constructor_calls_super;
use super::JsEmitter;

/// Emits registration metadata and constant/variant objects for every enum.
pub(crate) fn emit_enums(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    for enumeration in &program.enums {
        emit_enum(emitter, enumeration);
        emitter.blank_line();
    }
}

fn emit_enum(emitter: &mut JsEmitter<'_>, enumeration: &CoreEnum) {
    let name = emitter.enum_name(enumeration.id);
    let variant_names: Vec<String> = enumeration
        .variants
        .iter()
        .map(|variant| js_string_literal(&variant.name))
        .collect();
    emitter.line(&format!(
        "__tsp_register_enum({}, {}, {}, [{}]);",
        enumeration.id.0,
        js_string_literal(&enumeration.name),
        enumeration.is_tagged,
        variant_names.join(", ")
    ));
    emitter.line(&format!("const {name} = Object.freeze({{"));
    emitter.indent();
    for (index, variant) in enumeration.variants.iter().enumerate() {
        let key = computed_member_key(&variant.name, false);
        let value = if enumeration.is_tagged {
            tagged_variant_constructor(enumeration.id.0, index, variant.payload_len)
        } else {
            match &variant.const_value {
                Some(constant) => const_to_js(constant),
                None => format!("{index}n"),
            }
        };
        emitter.line(&format!("{key}: {value},"));
    }
    emitter.dedent();
    emitter.line("});");
}

fn tagged_variant_constructor(enum_id: u32, tag: usize, payload_len: usize) -> String {
    match payload_len {
        0 => format!("() => __tsp_enum({enum_id}, {tag})"),
        1 => format!("(value) => __tsp_enum({enum_id}, {tag}, value)"),
        _ => format!("(...payload) => __tsp_enum({enum_id}, {tag}, ...payload)"),
    }
}

/// Emits constructor functions and their arity / `super` metadata before any
/// class declaration so class static blocks can reference the hoisted names.
pub(crate) fn emit_constructors(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    for class in &program.classes {
        for &constructor in &class.constructors {
            let Some(function) = program.function(constructor) else {
                continue;
            };
            emitter.current_is_constructor = true;
            emit_free_function(emitter, function, Some(class.id));
            emitter.current_is_constructor = false;
            let name = emitter.function_reference(constructor);
            if constructor_calls_super(program, class.id, &function.body) {
                emitter.line(&format!("{name}.__tsp_calls_super = true;"));
            }
            let required = function
                .params
                .iter()
                .filter(|param| param.default.is_none() && !param.is_rest)
                .count();
            let has_rest = function.params.iter().any(|param| param.is_rest);
            emitter.line(&format!("{name}.__tsp_min_args = {required};"));
            if !has_rest {
                emitter.line(&format!(
                    "{name}.__tsp_max_args = {};",
                    function.params.len()
                ));
            }
            emitter.blank_line();
        }
    }
}

/// Emits every non-class, non-closure function as a top-level declaration.
pub(crate) fn emit_free_functions(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    for function in &program.functions {
        if function.is_macro {
            continue;
        }
        if !emitter.is_top_level_function(function.id) {
            continue;
        }
        emit_free_function(emitter, function, None);
        emitter.blank_line();
    }
}

fn function_keyword(is_async: bool, is_generator: bool) -> &'static str {
    match (is_async, is_generator) {
        (false, false) => "function ",
        (true, false) => "async function ",
        (false, true) => "function* ",
        (true, true) => "async function* ",
    }
}

fn emit_free_function(
    emitter: &mut JsEmitter<'_>,
    function: &CoreFunction,
    current_class: Option<ClassId>,
) {
    let name = emitter.function_reference(function.id);
    let scope = LocalScope::top_level(&emitter.names, current_class);
    emitter.push_scope(scope);
    emitter.begin_body(&function.body);
    let params = emitter.emit_params(&function.params);
    if function.is_generator {
        let inner_keyword = function_keyword(function.is_async, true);
        emitter.line(&format!("function {name}({params}) {{"));
        emitter.indent();
        emitter.line(&format!(
            "return __tsp_wrap_generator(({inner_keyword}() {{"
        ));
        emitter.indent();
        emitter.emit_stmts(&function.body);
        emitter.dedent();
        emitter.line("}).bind(this));");
        emitter.dedent();
        emitter.line("}");
    } else {
        let keyword = function_keyword(function.is_async, function.is_generator);
        emitter.line(&format!("{keyword}{name}({params}) {{"));
        emitter.indent();
        emitter.emit_stmts(&function.body);
        emitter.dedent();
        emitter.line("}");
    }
    emitter.pop_scope();
}

/// Emits every class in base-class-first order.
pub(crate) fn emit_classes(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    for index in class_order(program) {
        emit_class(emitter, &program.classes[index]);
        emitter.blank_line();
    }
}

fn class_order(program: &tsp_ir::ir::CoreProgram) -> Vec<usize> {
    let mut order = Vec::with_capacity(program.classes.len());
    let mut visited = HashSet::new();
    for class in &program.classes {
        visit_class(program, class.id, &mut visited, &mut order);
    }
    order
}

fn visit_class(
    program: &tsp_ir::ir::CoreProgram,
    id: ClassId,
    visited: &mut HashSet<ClassId>,
    order: &mut Vec<usize>,
) {
    if !visited.insert(id) {
        return;
    }
    let Some(class) = program.class(id) else {
        return;
    };
    if let Some(base) = class.base {
        visit_class(program, base, visited, order);
    }
    if let Some(index) = program.classes.iter().position(|class| class.id == id) {
        order.push(index);
    }
}

fn emit_class(emitter: &mut JsEmitter<'_>, class: &CoreClass) {
    let class_name = emitter.class_name(class.id);
    let header = match class.base {
        Some(base) => format!("class {class_name} extends {} {{", emitter.class_name(base)),
        None => format!("class {class_name} {{"),
    };
    emitter.line(&header);
    emitter.indent();

    emit_class_metadata(emitter, class);

    for field in class.fields.iter().filter(|field| field.is_static) {
        if let Some(default) = &field.default {
            let key = computed_member_key(&field.name, false);
            let default_text = emitter.emit_expr(default);
            emitter.line(&format!("static {key} = {default_text};"));
        }
    }

    for block in &class.static_blocks {
        emitter.line("static {");
        emitter.indent();
        let scope = LocalScope::top_level(&emitter.names, Some(class.id));
        emitter.push_scope(scope);
        emitter.begin_body(block);
        emitter.emit_stmts(block);
        emitter.pop_scope();
        emitter.dedent();
        emitter.line("}");
    }

    for method in &class.methods {
        if method.is_abstract {
            continue;
        }
        emit_method(emitter, class, method.func, &method.name, method.is_static);
    }

    let mut declared: HashSet<&str> = class
        .methods
        .iter()
        .filter(|method| !method.is_static)
        .map(|method| method.name.as_str())
        .collect();
    for method in &class.default_methods {
        if method.is_abstract || method.is_static {
            continue;
        }
        if !declared.insert(method.name.as_str()) {
            continue;
        }
        emit_method(emitter, class, method.func, &method.name, false);
    }

    emitter.dedent();
    emitter.line("}");

    emit_instance_field_initializers(emitter, class, &class_name);
}

fn emit_class_metadata(emitter: &mut JsEmitter<'_>, class: &CoreClass) {
    emitter.line("static {");
    emitter.indent();
    emitter.line("this.__tsp_is_class = true;");
    let constructor_names: Vec<String> = class
        .constructors
        .iter()
        .map(|constructor| emitter.function_reference(*constructor))
        .collect();
    emitter.line(&format!(
        "this.__tsp_ctors = [{}];",
        constructor_names.join(", ")
    ));
    let interface_ids: Vec<String> = class
        .interfaces
        .iter()
        .map(|symbol| emitter.interface_id(symbol).to_string())
        .collect();
    if interface_ids.is_empty() {
        emitter.line("this.prototype.__tsp_interfaces = new Set();");
    } else {
        emitter.line(&format!(
            "this.prototype.__tsp_interfaces = new Set([{}]);",
            interface_ids.join(", ")
        ));
    }
    emitter.line(&format!(
        "__tsp_register_class({}, this, {});",
        class.id.0,
        js_string_literal(&class.name)
    ));
    emitter.dedent();
    emitter.line("}");
}

fn emit_method(
    emitter: &mut JsEmitter<'_>,
    class: &CoreClass,
    func_id: FuncId,
    name: &str,
    is_static: bool,
) {
    let program = emitter.program;
    let Some(function) = program.function(func_id) else {
        return;
    };
    let scope = LocalScope::top_level(&emitter.names, Some(class.id));
    emitter.push_scope(scope);
    emitter.begin_body(&function.body);
    let params = emitter.emit_params(&function.params);
    let key = computed_member_key(name, !is_static);
    let mut prefix = String::new();
    if is_static {
        prefix.push_str("static ");
    }
    if function.is_generator {
        prefix.push_str("");
    } else if function.is_async {
        prefix.push_str("async ");
    }
    emitter.line(&format!("{prefix}{key}({params}) {{"));
    emitter.indent();
    if function.is_generator {
        let inner_keyword = function_keyword(function.is_async, true);
        emitter.line(&format!(
            "return __tsp_wrap_generator(({inner_keyword}() {{"
        ));
        emitter.indent();
        emitter.emit_stmts(&function.body);
        emitter.dedent();
        emitter.line("}).bind(this));");
    } else {
        emitter.emit_stmts(&function.body);
    }
    emitter.dedent();
    emitter.line("}");
    emitter.pop_scope();
}

fn emit_instance_field_initializers(
    emitter: &mut JsEmitter<'_>,
    class: &CoreClass,
    class_name: &str,
) {
    let fields: Vec<(&str, &CoreExpr)> = class
        .fields
        .iter()
        .filter(|field| !field.is_static)
        .filter_map(|field| {
            field
                .default
                .as_ref()
                .map(|default| (field.name.as_str(), default))
        })
        .collect();
    if fields.is_empty() {
        return;
    }
    emitter.line(&format!("{class_name}.__tsp_init_fields = function () {{"));
    emitter.indent();
    let scope = LocalScope::top_level(&emitter.names, Some(class.id));
    emitter.push_scope(scope);
    for (field_name, default) in fields {
        let default_text = emitter.emit_expr(default);
        emitter.line(&format!(
            "this[{}] = {default_text};",
            js_string_literal(field_name)
        ));
    }
    emitter.pop_scope();
    emitter.dedent();
    emitter.line("};");
}

/// Declares every module-level global without its initializer. Values are
/// assigned inside the owning module's initialization function.
pub(crate) fn emit_global_declarations(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    if program.globals.is_empty() {
        return;
    }
    for global in &program.globals {
        let name = emitter.global_name(global.id);
        emitter.line(&format!("let {name};"));
    }
    emitter.blank_line();
}

fn module_init_function_name(index: usize) -> String {
    format!("__tsp_init_module_{index}")
}

/// Emits one async initializer per module (in dependency order) and awaits
/// them at top level. Globals are assigned before the module's init statements.
pub(crate) fn emit_modules(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    let order = emitter.module_order.clone();
    let mut pending: Vec<String> = Vec::new();
    for index in order {
        let module = &program.modules[index];
        if module.is_stdlib {
            continue;
        }
        let has_global_initializers = module.globals.iter().any(|global_id| {
            program
                .global(*global_id)
                .is_some_and(|global| global.init.is_some())
        });
        if !has_global_initializers && module.init_stmts.is_empty() {
            continue;
        }
        let function_name = module_init_function_name(index);
        emitter.line(&format!("async function {function_name}() {{"));
        emitter.indent();
        let scope = LocalScope::top_level(&emitter.names, None);
        emitter.push_scope(scope);
        emitter.begin_body(&module.init_stmts);
        for global_id in &module.globals {
            let Some(global) = program.global(*global_id) else {
                continue;
            };
            if let Some(init) = &global.init {
                let value = emitter.emit_expr(init);
                let global_name = emitter.global_name(global.id);
                emitter.line(&format!("{global_name} = {value};"));
            }
        }
        emitter.emit_stmts(&module.init_stmts);
        emitter.pop_scope();
        emitter.dedent();
        emitter.line("}");
        emitter.blank_line();
        pending.push(function_name);
    }
    for function_name in pending {
        emitter.line(&format!("await {function_name}();"));
    }
    if !emitter.out.is_empty() {
        emitter.blank_line();
    }
}

/// Exports the entry module's value exports from the bundled ES module.
pub(crate) fn emit_entry_exports(emitter: &mut JsEmitter<'_>) {
    let program = emitter.program;
    let Some(entry) = program
        .modules
        .iter()
        .find(|module| module.id == program.entry)
    else {
        return;
    };
    let mut bindings: Vec<(SymbolId, String)> = Vec::new();
    for global in &program.globals {
        if global.module == program.entry {
            bindings.push((global.symbol, emitter.global_name(global.id)));
        }
    }
    for class in &program.classes {
        bindings.push((class.symbol, emitter.class_name(class.id)));
    }
    for enumeration in &program.enums {
        bindings.push((enumeration.symbol, emitter.enum_name(enumeration.id)));
    }
    for function in &program.functions {
        if function.is_macro {
            continue;
        }
        if let Some(symbol) = &function.symbol {
            if emitter.is_top_level_function(function.id) {
                bindings.push((*symbol, emitter.function_reference(function.id)));
            }
        }
    }
    let mut lines = Vec::new();
    for export in &entry.exports {
        if export.is_type_only {
            continue;
        }
        let Some(symbol) = &export.symbol else {
            continue;
        };
        let Some((_, js_name)) = bindings.iter().find(|(candidate, _)| candidate == symbol) else {
            continue;
        };
        let is_plain = export.name == "default" || is_identifier(&export.name);
        let line = if js_name == &export.name && is_plain {
            format!("export {{ {js_name} }};")
        } else if is_plain {
            format!("export {{ {js_name} as {} }};", export.name)
        } else {
            format!(
                "export {{ {js_name} as {} }};",
                js_string_literal(&export.name)
            )
        };
        lines.push(line);
    }
    for line in lines {
        emitter.line(&line);
    }
}
