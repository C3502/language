//! Declaration emission: enums, constructors, free functions, classes,
//! globals, module initialization, and entry-module exports.
//!
//! Classes become real JavaScript classes: instance fields are initialized by
//! a runtime-invoked `__tsp_init_fields` function, constructors are hoisted
//! top-level functions attached through `__tsp_ctors`, and interface markers
//! are recorded on the prototype so `__tsp_is` can walk the chain.

use std::collections::HashSet;

use tsp_ir::ir::{ClassId, CoreClass, CoreEnum, CoreExpr, CoreFunction, CoreStmt, FuncId};
use tsp_sema::SymbolId;

use super::names::{
    computed_member_key, const_to_js, is_identifier, js_string_literal, property_access,
};
use super::stmt::LocalScope;
use super::walk::{constructor_calls_super, expr_contains_await, stmts_contain_await};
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

    for method in &class.methods {
        if method.is_abstract {
            continue;
        }
        emit_method(
            emitter,
            class,
            method.func,
            &method.dispatch_name,
            method.is_static,
        );
    }

    let mut declared: HashSet<&str> = class
        .methods
        .iter()
        .filter(|method| !method.is_static)
        .map(|method| method.dispatch_name.as_str())
        .collect();
    for method in &class.default_methods {
        if method.is_abstract || method.is_static {
            continue;
        }
        if !declared.insert(method.dispatch_name.as_str()) {
            continue;
        }
        emit_method(emitter, class, method.func, &method.dispatch_name, false);
    }

    emitter.dedent();
    emitter.line("}");

    // Preserve the source-name property for reads of a method as a value.
    let defaults = class.default_methods.iter().filter(|default| {
        !class
            .methods
            .iter()
            .any(|method| !method.is_static && method.name == default.name)
    });
    for method in class.methods.iter().chain(defaults) {
        if !method.is_abstract && method.name != method.dispatch_name {
            emit_method_alias(
                emitter,
                class.id,
                &method.name,
                class.id,
                &method.dispatch_name,
                method.is_static,
            );
        }
    }
    for alias in &class.method_aliases {
        emit_method_alias(
            emitter,
            class.id,
            &alias.slot,
            alias.owner,
            &alias.implementation,
            alias.is_static,
        );
    }
    emit_instance_field_initializers(emitter, class, &class_name);
}

fn emit_method_alias(
    emitter: &mut JsEmitter<'_>,
    receiver: ClassId,
    slot: &str,
    owner: ClassId,
    implementation: &str,
    is_static: bool,
) {
    let target = |class| {
        let name = emitter.class_name(class);
        if is_static {
            name
        } else {
            format!("{name}.prototype")
        }
    };
    // Copy the implementation, not its body, retaining the lexical home of `super`.
    let left = property_access(&target(receiver), slot);
    let right = property_access(&target(owner), implementation);
    emitter.line(&format!("{left} = {right};"));
}

/// Emits user static field initializers and static blocks from the owning
/// module initializer.  Keeping these out of the class body avoids evaluating
/// them while module globals are still in their temporal dead zone.
fn emit_class_static_initializer(
    emitter: &mut JsEmitter<'_>,
    class: &CoreClass,
    initializer: &StaticInitializer,
) {
    let class_name = emitter.class_name(class.id);
    let scope = LocalScope::top_level(&emitter.names, Some(class.id));
    emitter.push_scope(scope);
    match initializer {
        StaticInitializer::Field { name, default } => {
            let key = computed_member_key(name, false);
            let default_text = emitter.emit_expr(default);
            let function = if expr_contains_await(default) {
                "async function"
            } else {
                "function"
            };
            let await_prefix = if expr_contains_await(default) {
                "await "
            } else {
                ""
            };
            emitter.line(&format!(
                "{class_name}.{key} = {await_prefix}({function} () {{ return {default_text}; }}).call({class_name});"
            ));
        }
        StaticInitializer::Block(block) => {
            emitter.begin_body(block);
            if !block.is_empty() {
                let is_async = stmts_contain_await(block);
                if is_async {
                    emitter.line("await (async function () {");
                } else {
                    emitter.line("(function () {");
                }
                emitter.indent();
                emitter.emit_stmts(block);
                emitter.dedent();
                emitter.line(&format!("}}).call({class_name});"));
            }
        }
    }
    emitter.pop_scope();
}

#[derive(Clone)]
enum StaticInitializer {
    Field { name: String, default: CoreExpr },
    Block(Vec<tsp_ir::ir::CoreStmt>),
}

/// Reconstructs source order for static fields and blocks from the spans
/// carried by their lowered initializers. Core IR stores the two categories
/// separately, but every non-empty initializer still retains its source start.
fn ordered_static_initializers(class: &CoreClass) -> Vec<(u32, StaticInitializer)> {
    let mut result = Vec::new();
    for field in class.fields.iter().filter(|field| field.is_static) {
        if let Some(default) = &field.default {
            result.push((
                default.span.start,
                StaticInitializer::Field {
                    name: field.name.clone(),
                    default: default.clone(),
                },
            ));
        }
    }
    for block in &class.static_blocks {
        if let Some(start) = block_start(block) {
            result.push((start, StaticInitializer::Block(block.clone())));
        }
    }
    result.sort_by_key(|(start, _)| *start);
    result
}

fn block_start(block: &[CoreStmt]) -> Option<u32> {
    block.iter().filter_map(stmt_start).min()
}

fn stmt_start(stmt: &CoreStmt) -> Option<u32> {
    match stmt {
        CoreStmt::Let { init, .. } => init.as_ref().map(|expr| expr.span.start),
        CoreStmt::Assign { value, .. } | CoreStmt::Expr(value) => Some(value.span.start),
        CoreStmt::Block(stmts) => block_start(stmts),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => [
            Some(cond.span.start),
            block_start(then_branch),
            block_start(else_branch),
        ]
        .into_iter()
        .flatten()
        .min(),
        CoreStmt::Loop {
            cond, body, step, ..
        } => cond
            .as_ref()
            .map(|expr| expr.span.start)
            .into_iter()
            .chain(block_start(body))
            .chain(block_start(step))
            .min(),
        CoreStmt::Break(_) | CoreStmt::Continue(_) => None,
        CoreStmt::Try {
            body,
            catch_body,
            finally_body,
            ..
        } => [
            block_start(body),
            block_start(catch_body),
            block_start(finally_body),
        ]
        .into_iter()
        .flatten()
        .min(),
        CoreStmt::Return(value) => value.as_ref().map(|expr| expr.span.start),
        CoreStmt::Trap { span, .. } => Some(span.start),
    }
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
/// them at top level. All executable module items are sorted by their source
/// span so globals, class static initializers, and top-level statements retain
/// their original interleaving.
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
        let has_class_initializers = module.classes.iter().any(|class_id| {
            program.class(*class_id).is_some_and(|class| {
                class
                    .fields
                    .iter()
                    .any(|field| field.is_static && field.default.is_some())
                    || !class.static_blocks.is_empty()
            })
        });
        if !has_global_initializers && !has_class_initializers && module.init_stmts.is_empty() {
            continue;
        }
        let function_name = module_init_function_name(index);
        emitter.line(&format!("async function {function_name}() {{"));
        emitter.indent();
        let scope = LocalScope::top_level(&emitter.names, None);
        emitter.push_scope(scope);
        emitter.begin_body(&module.init_stmts);

        #[derive(Clone)]
        enum ModuleInitializer {
            Global(tsp_ir::ir::GlobalId),
            Class {
                class_id: ClassId,
                initializer: StaticInitializer,
            },
            Stmt(CoreStmt),
        }

        let mut items: Vec<(u32, usize, ModuleInitializer)> = Vec::new();
        let mut sequence = 0usize;
        for global_id in &module.globals {
            let Some(global) = program.global(*global_id) else {
                continue;
            };
            if let Some(init) = &global.init {
                items.push((
                    init.span.start,
                    sequence,
                    ModuleInitializer::Global(global.id),
                ));
                sequence += 1;
            }
        }
        for class_id in &module.classes {
            let Some(class) = program.class(*class_id) else {
                continue;
            };
            for (start, initializer) in ordered_static_initializers(class) {
                items.push((
                    start,
                    sequence,
                    ModuleInitializer::Class {
                        class_id: class.id,
                        initializer,
                    },
                ));
                sequence += 1;
            }
        }
        for stmt in &module.init_stmts {
            items.push((
                stmt_start(stmt).unwrap_or(u32::MAX),
                sequence,
                ModuleInitializer::Stmt(stmt.clone()),
            ));
            sequence += 1;
        }
        items.sort_by_key(|(start, sequence, _)| (*start, *sequence));

        for (_, _, item) in items {
            match item {
                ModuleInitializer::Global(global_id) => {
                    let Some(global) = program.global(global_id) else {
                        continue;
                    };
                    let Some(init) = &global.init else {
                        continue;
                    };
                    let value = emitter.emit_expr(init);
                    let global_name = emitter.global_name(global.id);
                    emitter.line(&format!("{global_name} = {value};"));
                }
                ModuleInitializer::Class {
                    class_id,
                    initializer,
                } => {
                    if let Some(class) = program.class(class_id) {
                        emit_class_static_initializer(emitter, class, &initializer);
                    }
                }
                ModuleInitializer::Stmt(stmt) => {
                    // Static blocks have their own body-local assignment scan;
                    // restore the module scan before emitting each top-level
                    // statement so immutable locals are still declared `let`
                    // when later statements assign to them.
                    emitter.begin_body(&module.init_stmts);
                    emitter.emit_stmts(std::slice::from_ref(&stmt));
                }
            }
        }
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
        bindings.push((global.symbol, emitter.global_name(global.id)));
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
