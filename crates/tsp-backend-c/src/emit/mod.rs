//! C11 emitter orchestration.
//!
//! The emitter consumes only [`tsp_ir::CoreProgram`].  Runtime C sources are
//! embedded from `runtime/`, generated functions are emitted into a buffer so
//! RTTI descriptors can be interned on demand, and finally the translation
//! unit is assembled as: runtime, forward declarations, metadata tables,
//! function definitions, and `main`.

mod decl;
mod expr;
mod generator;
mod names;
mod stmt;
mod types;

use std::collections::{HashMap, HashSet};

use tsp_ir::{
    ClassId, CoreFunction, CoreProgram, EnumId, FuncId, LocalId, LoopId, RuntimeTypeDesc,
};
use tsp_sema::SymbolId;

pub(crate) use names::{c_float_literal, c_ident, c_int_literal, c_string_literal};

pub(crate) const RUNTIME_HEADER: &str = include_str!("../../runtime/tsp_runtime.h");
pub(crate) const RUNTIME_FFI_HEADER: &str = include_str!("../../runtime/tsp_runtime_ffi.h");
const RUNTIME_FILES: &[(&str, &str)] = &[
    ("tsp_alloc.c", include_str!("../../runtime/tsp_alloc.c")),
    (
        "tsp_int_float.c",
        include_str!("../../runtime/tsp_int_float.c"),
    ),
    ("tsp_string.c", include_str!("../../runtime/tsp_string.c")),
    ("tsp_regexp.c", include_str!("../../runtime/tsp_regexp.c")),
    ("tsp_object.c", include_str!("../../runtime/tsp_object.c")),
    (
        "tsp_collections.c",
        include_str!("../../runtime/tsp_collections.c"),
    ),
    (
        "tsp_array_callbacks.c",
        include_str!("../../runtime/tsp_array_callbacks.c"),
    ),
    (
        "tsp_array_mutation.c",
        include_str!("../../runtime/tsp_array_mutation.c"),
    ),
    (
        "tsp_array_transform.c",
        include_str!("../../runtime/tsp_array_transform.c"),
    ),
    (
        "tsp_array_methods.c",
        include_str!("../../runtime/tsp_array_methods.c"),
    ),
    (
        "tsp_generator.c",
        include_str!("../../runtime/tsp_generator.c"),
    ),
    ("tsp_promise.c", include_str!("../../runtime/tsp_promise.c")),
    ("tsp_error.c", include_str!("../../runtime/tsp_error.c")),
    (
        "tsp_std_parse.c",
        include_str!("../../runtime/tsp_std_parse.c"),
    ),
    (
        "tsp_std_string.c",
        include_str!("../../runtime/tsp_std_string.c"),
    ),
    ("tsp_std.c", include_str!("../../runtime/tsp_std.c")),
    ("tsp_json.c", include_str!("../../runtime/tsp_json.c")),
    (
        "tsp_json_parse.c",
        include_str!("../../runtime/tsp_json_parse.c"),
    ),
    ("tsp_math.c", include_str!("../../runtime/tsp_math.c")),
    ("tsp_process.c", include_str!("../../runtime/tsp_process.c")),
    ("tsp_timers.c", include_str!("../../runtime/tsp_timers.c")),
    (
        "tsp_timers_builtin.c",
        include_str!("../../runtime/tsp_timers_builtin.c"),
    ),
    (
        "tsp_encoding.c",
        include_str!("../../runtime/tsp_encoding.c"),
    ),
    ("tsp_date.c", include_str!("../../runtime/tsp_date.c")),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FuncRole {
    Plain,
    Closure,
    Method(ClassId),
    Constructor(ClassId),
    StaticMethod(ClassId),
}

#[derive(Debug)]
pub(crate) enum ControlFrame {
    Loop {
        id: LoopId,
        uid: u32,
        break_label: String,
        continue_label: String,
        break_used: bool,
        continue_used: bool,
    },
    Try {
        finally_label: String,
        check_label: String,
        ctrl_used: bool,
        check_used: bool,
        in_catch: bool,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TypeDescEntry {
    pub(crate) kind: &'static str,
    pub(crate) type_id: u32,
    pub(crate) display: String,
    pub(crate) members: Vec<usize>,
}

pub(crate) struct CEmitter<'a> {
    pub(crate) program: &'a CoreProgram,
    pub(crate) out: String,
    pub(crate) indent: usize,
    pub(crate) locals: usize,
    pub(crate) temp_base: usize,
    pub(crate) temp_count: usize,
    pub(crate) label_counter: usize,
    pub(crate) loop_counter: u32,
    pub(crate) frames: Vec<ControlFrame>,
    pub(crate) boxed_locals: HashSet<LocalId>,
    pub(crate) capture_locals: HashSet<LocalId>,
    pub(crate) needs_ctrl: bool,
    pub(crate) needs_ctrl_loop: bool,
    pub(crate) current_class: Option<ClassId>,
    pub(crate) current_is_static: bool,
    pub(crate) current_is_constructor: bool,
    pub(crate) current_is_async: bool,
    pub(crate) current_is_generator: bool,
    pub(crate) generator_states: usize,
    pub(crate) self_override: Option<String>,
    pub(crate) class_type_ids: HashMap<ClassId, u32>,
    pub(crate) enum_type_ids: HashMap<EnumId, u32>,
    pub(crate) interface_ids: Vec<(SymbolId, u32)>,
    pub(crate) type_descs: Vec<TypeDescEntry>,
    pub(crate) next_type_id: u32,
    pub(crate) func_roles: HashMap<FuncId, FuncRole>,
    pub(crate) closure_funcs: HashSet<FuncId>,
}

pub fn emit_program(program: &CoreProgram) -> String {
    CEmitter::new(program).run()
}

/// Inlines the Rust FFI declarations into `tsp_runtime.h` for compilation.
pub(crate) fn runtime_header_bundle() -> String {
    RUNTIME_HEADER.replace("#include \"tsp_runtime_ffi.h\"", RUNTIME_FFI_HEADER)
}

/// Renders the shared C11 runtime header followed by every runtime module with
/// its local `#include "tsp_runtime.h"` removed.
pub(crate) fn runtime_bundle() -> String {
    let mut code = String::new();
    code.push_str(&runtime_header_bundle());
    code.push('\n');
    for (name, source) in RUNTIME_FILES {
        code.push_str(&format!("\n/* ---- embedded runtime: {name} ---- */\n"));
        code.push_str(&strip_runtime_include(source));
        code.push('\n');
    }
    code
}

/// Emits the self-contained translation unit and the user-only translation
/// unit, which includes `tsp_runtime.h` and assumes the runtime is linked
/// separately.
pub(crate) fn emit_program_parts(program: &CoreProgram) -> (String, String) {
    let generated = CEmitter::new(program).run_generated();
    let mut self_contained = String::new();
    self_contained.push_str("/* Generated by tsp-backend-c. Do not edit by hand. */\n\n");
    self_contained.push_str(&runtime_bundle());
    self_contained.push_str(&generated);

    let mut user_only = String::new();
    user_only.push_str("/* Generated by tsp-backend-c. Do not edit by hand. */\n\n");
    user_only.push_str("#include \"tsp_runtime.h\"\n");
    user_only.push_str(&generated);
    (self_contained, user_only)
}

impl<'a> CEmitter<'a> {
    fn new(program: &'a CoreProgram) -> Self {
        let mut emitter = Self {
            program,
            out: String::new(),
            indent: 1,
            locals: 0,
            temp_base: 1,
            temp_count: 0,
            label_counter: 0,
            loop_counter: 0,
            frames: Vec::new(),
            boxed_locals: HashSet::new(),
            capture_locals: HashSet::new(),
            needs_ctrl: false,
            needs_ctrl_loop: false,
            current_class: None,
            current_is_static: false,
            current_is_constructor: false,
            current_is_async: false,
            current_is_generator: false,
            generator_states: 0,
            self_override: None,
            class_type_ids: HashMap::new(),
            enum_type_ids: HashMap::new(),
            interface_ids: Vec::new(),
            type_descs: Vec::new(),
            next_type_id: 1,
            func_roles: HashMap::new(),
            closure_funcs: HashSet::new(),
        };
        emitter.assign_type_ids();
        emitter.assign_interface_ids();
        emitter.classify_functions();
        emitter
    }

    fn assign_type_ids(&mut self) {
        for class in &self.program.classes {
            let id = self.next_type_id;
            self.next_type_id += 1;
            self.class_type_ids.insert(class.id, id);
        }
        for enumeration in &self.program.enums {
            let id = self.next_type_id;
            self.next_type_id += 1;
            self.enum_type_ids.insert(enumeration.id, id);
        }
    }

    fn assign_interface_ids(&mut self) {
        let interface_lists: Vec<Vec<SymbolId>> = self
            .program
            .classes
            .iter()
            .map(|class| class.interfaces.clone())
            .collect();
        for interfaces in interface_lists {
            for symbol in interfaces {
                self.interface_type_id(symbol);
            }
        }
    }

    fn classify_functions(&mut self) {
        for class in &self.program.classes {
            for &ctor in &class.constructors {
                self.func_roles
                    .insert(ctor, FuncRole::Constructor(class.id));
            }
            for method in &class.methods {
                let role = if method.is_static {
                    FuncRole::StaticMethod(class.id)
                } else {
                    FuncRole::Method(class.id)
                };
                self.func_roles.insert(method.func, role);
            }
            for method in &class.default_methods {
                let role = if method.is_static {
                    FuncRole::StaticMethod(class.id)
                } else {
                    FuncRole::Method(class.id)
                };
                self.func_roles.entry(method.func).or_insert(role);
            }
        }
        for func in &self.program.functions {
            if !func.captures.is_empty() {
                self.closure_funcs.insert(func.id);
            }
        }
        for func in &self.program.functions {
            let mut found = HashSet::new();
            decl::collect_make_closures_in_stmts(&func.body, &mut found);
            for param in &func.params {
                if let Some(default) = &param.default {
                    decl::collect_make_closures_in_expr(default, &mut found);
                }
            }
            self.closure_funcs.extend(found);
        }
        for module in &self.program.modules {
            let mut found = HashSet::new();
            decl::collect_make_closures_in_stmts(&module.init_stmts, &mut found);
            self.closure_funcs.extend(found);
        }
        for class in &self.program.classes {
            for field in &class.fields {
                if let Some(default) = &field.default {
                    let mut found = HashSet::new();
                    decl::collect_make_closures_in_expr(default, &mut found);
                    self.closure_funcs.extend(found);
                }
            }
            for block in &class.static_blocks {
                let mut found = HashSet::new();
                decl::collect_make_closures_in_stmts(block, &mut found);
                self.closure_funcs.extend(found);
            }
        }
    }

    pub(crate) fn role_of(&self, func: &CoreFunction) -> FuncRole {
        if let Some(role) = self.func_roles.get(&func.id) {
            return *role;
        }
        if self.closure_funcs.contains(&func.id) {
            FuncRole::Closure
        } else {
            FuncRole::Plain
        }
    }

    pub(crate) fn class_type_id(&self, class: ClassId) -> u32 {
        *self.class_type_ids.get(&class).unwrap_or(&0)
    }

    pub(crate) fn function_by_id(&self, id: FuncId) -> Option<&CoreFunction> {
        self.program.function(id)
    }

    pub(crate) fn func_c_name(&self, id: FuncId) -> String {
        match self.function_by_id(id) {
            Some(func) => format!("tsp_fn_{}_{}", func.id.0, c_ident(&func.mangled_name)),
            None => format!("tsp_fn_{}", id.0),
        }
    }

    pub(crate) fn enum_type_id(&self, enumeration: EnumId) -> u32 {
        if enumeration == tsp_ir::ITERATOR_RESULT_ENUM {
            return 0xFFFF_FFF0;
        }
        if enumeration == tsp_ir::JSON_VALUE_ENUM {
            return 0xFFFF_FFE0;
        }
        if enumeration == tsp_ir::ORDERING_ENUM {
            return 0xFFFF_FFD0;
        }
        if enumeration == tsp_ir::MONTH_ENUM {
            return 0xFFFF_FFC0;
        }
        if enumeration == tsp_ir::WEEKDAY_ENUM {
            return 0xFFFF_FFB0;
        }
        if enumeration == tsp_ir::BASE64_ALPHABET_ENUM {
            return 0xFFFF_FFA0;
        }
        if enumeration == tsp_ir::TEXT_ENCODING_ENUM {
            return 0xFFFF_FF90;
        }
        if enumeration == tsp_ir::PROMISE_SETTLED_RESULT_ENUM {
            return 0xFFFF_FF80;
        }
        if enumeration == tsp_ir::SETTLE_MODE_ENUM {
            return 0xFFFF_FF70;
        }
        *self.enum_type_ids.get(&enumeration).unwrap_or(&0)
    }

    pub(crate) fn lookup_interface_type_id(&self, symbol: &SymbolId) -> u32 {
        for (existing, id) in &self.interface_ids {
            if existing == symbol {
                return *id;
            }
        }
        0
    }

    pub(crate) fn interface_type_id(&mut self, symbol: SymbolId) -> u32 {
        for (existing, id) in &self.interface_ids {
            if *existing == symbol {
                return *id;
            }
        }
        let id = self.next_type_id;
        self.next_type_id += 1;
        self.interface_ids.push((symbol, id));
        id
    }

    pub(crate) fn intern_type_desc(&mut self, desc: &RuntimeTypeDesc) -> usize {
        let entry = match desc {
            RuntimeTypeDesc::Int => TypeDescEntry {
                kind: "TSP_TYPE_INT",
                type_id: 0,
                display: "Int".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Float => TypeDescEntry {
                kind: "TSP_TYPE_FLOAT",
                type_id: 0,
                display: "Float".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::String => TypeDescEntry {
                kind: "TSP_TYPE_STRING",
                type_id: 0,
                display: "String".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Bool => TypeDescEntry {
                kind: "TSP_TYPE_BOOL",
                type_id: 0,
                display: "Boolean".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Null => TypeDescEntry {
                kind: "TSP_TYPE_NULL",
                type_id: 0,
                display: "null".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Undefined => TypeDescEntry {
                kind: "TSP_TYPE_UNDEFINED",
                type_id: 0,
                display: "undefined".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Class(class, name) => TypeDescEntry {
                kind: "TSP_TYPE_CLASS",
                type_id: self.class_type_id(*class),
                display: name.clone(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Interface(symbol, name) => TypeDescEntry {
                kind: "TSP_TYPE_INTERFACE",
                type_id: self.interface_type_id(*symbol),
                display: name.clone(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Enum(enumeration, name) => TypeDescEntry {
                kind: "TSP_TYPE_ENUM",
                type_id: self.enum_type_id(*enumeration),
                display: name.clone(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Union(members) => {
                let ids = members
                    .iter()
                    .map(|member| self.intern_type_desc(member))
                    .collect();
                TypeDescEntry {
                    kind: "TSP_TYPE_UNION",
                    type_id: 0,
                    display: "union".to_string(),
                    members: ids,
                }
            }
            RuntimeTypeDesc::Intersection(members) => {
                let ids = members
                    .iter()
                    .map(|member| self.intern_type_desc(member))
                    .collect();
                TypeDescEntry {
                    kind: "TSP_TYPE_INTERSECTION",
                    type_id: 0,
                    display: "intersection".to_string(),
                    members: ids,
                }
            }
            RuntimeTypeDesc::Unknown => TypeDescEntry {
                kind: "TSP_TYPE_UNKNOWN",
                type_id: 0,
                display: "unknown".to_string(),
                members: Vec::new(),
            },
        };
        let index = self.type_descs.len();
        self.type_descs.push(entry);
        index
    }

    fn run(self) -> String {
        let generated = self.run_generated();
        let mut code = String::new();
        code.push_str("/* Generated by tsp-backend-c. Do not edit by hand. */\n\n");
        code.push_str(&runtime_bundle());
        code.push_str(&generated);
        code
    }

    fn run_generated(mut self) -> String {
        let mut functions_code = String::new();

        let functions = self.program.functions.clone();
        for func in &functions {
            if func.is_macro {
                continue;
            }
            let code = decl::emit_function(&mut self, func);
            functions_code.push_str(&code);
            functions_code.push('\n');
        }

        let classes = self.program.classes.clone();
        for class in &classes {
            let code = decl::emit_class_init(&mut self, class);
            functions_code.push_str(&code);
            functions_code.push('\n');
        }

        let modules = self.program.modules.clone();
        for (index, module) in modules.iter().enumerate() {
            let code = decl::emit_module_init(&mut self, module, index);
            functions_code.push_str(&code);
            functions_code.push('\n');
        }

        let forward_decls = decl::emit_forward_declarations(&self);
        let metadata = types::emit_metadata(&mut self);
        let main_code = decl::emit_main(&self);

        let mut code = String::new();
        code.push_str("\n/* ---- generated forward declarations ---- */\n");
        code.push_str(&forward_decls);
        code.push_str("\n/* ---- generated metadata ---- */\n");
        code.push_str(&metadata);
        code.push_str("\n/* ---- generated functions ---- */\n");
        code.push_str(&functions_code);
        code.push_str("\n/* ---- program entry ---- */\n");
        code.push_str(&main_code);
        code
    }

    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    pub(crate) fn alloc_temp(&mut self) -> usize {
        let slot = self.temp_base + self.temp_count;
        self.temp_count += 1;
        slot
    }

    pub(crate) fn alloc_temps(&mut self, count: usize) -> usize {
        let base = self.temp_base + self.temp_count;
        self.temp_count += count;
        base
    }

    pub(crate) fn local_get_expr(&self, local: LocalId) -> String {
        let slot = format!("slots[{}]", local.0);
        if self.boxed_locals.contains(&local) {
            format!("tsp_box_get({slot})")
        } else {
            slot
        }
    }

    pub(crate) fn current_self_expr(&self) -> String {
        self.self_override
            .clone()
            .unwrap_or_else(|| "self".to_string())
    }

    pub(crate) fn ctrl_var(&self) -> &'static str {
        if self.current_is_generator {
            "generator->ctrl"
        } else {
            "tsp_ctrl"
        }
    }

    pub(crate) fn ctrl_loop_var(&self) -> &'static str {
        if self.current_is_generator {
            "generator->ctrl_loop"
        } else {
            "tsp_ctrl_loop"
        }
    }

    pub(crate) fn fresh_label(&mut self, prefix: &str) -> String {
        let id = self.label_counter;
        self.label_counter += 1;
        format!("tsp_{prefix}_{id}")
    }

    pub(crate) fn capture_output(&mut self, action: impl FnOnce(&mut Self)) -> String {
        let saved = std::mem::take(&mut self.out);
        action(self);
        std::mem::replace(&mut self.out, saved)
    }

    pub(crate) fn begin_function(
        &mut self,
        locals: usize,
        boxed_locals: HashSet<LocalId>,
        capture_locals: HashSet<LocalId>,
        role: FuncRole,
        self_override: Option<String>,
    ) {
        self.out.clear();
        self.indent = 1;
        self.locals = locals;
        self.temp_base = locals + 1;
        self.temp_count = 0;
        self.label_counter = 0;
        self.loop_counter = 0;
        self.frames.clear();
        self.boxed_locals = boxed_locals;
        self.capture_locals = capture_locals;
        self.needs_ctrl = false;
        self.needs_ctrl_loop = false;
        self.self_override = self_override;
        self.current_class = match role {
            FuncRole::Method(class)
            | FuncRole::Constructor(class)
            | FuncRole::StaticMethod(class) => Some(class),
            _ => None,
        };
        self.current_is_static = matches!(role, FuncRole::StaticMethod(_));
        self.current_is_constructor = matches!(role, FuncRole::Constructor(_));
        self.current_is_async = false;
        self.current_is_generator = false;
        self.generator_states = 0;
    }

    pub(crate) fn finish_function(&mut self, name: &str) -> String {
        let total = self.temp_base + self.temp_count;
        let body = std::mem::take(&mut self.out);
        let mut code = String::new();
        code.push_str(&format!(
            "TspValue {name}(TspValue self, TspClosure *closure, uint32_t argc, TspValue *args) {{\n"
        ));
        code.push_str("  (void)self;\n");
        code.push_str("  (void)closure;\n");
        code.push_str("  (void)argc;\n");
        code.push_str("  (void)args;\n");
        code.push_str(&format!("  TspValue slots[{total}];\n"));
        code.push_str(&format!(
            "  for (size_t i = 0; i < {total}; i++) {{\n    slots[i] = tsp_undefined();\n  }}\n"
        ));
        code.push_str("  TspRootFrame root_frame;\n");
        code.push_str(&format!(
            "  tsp_gc_push_roots(&root_frame, slots, {total});\n"
        ));
        if self.needs_ctrl {
            code.push_str("  int tsp_ctrl = 0;\n");
            code.push_str("  (void)tsp_ctrl;\n");
        }
        if self.needs_ctrl_loop {
            code.push_str("  uint32_t tsp_ctrl_loop = 0;\n");
            code.push_str("  (void)tsp_ctrl_loop;\n");
        }
        if self.current_is_async {
            code.push_str("  TspValue tsp_return_value = tsp_undefined();\n");
            code.push_str("  (void)tsp_return_value;\n");
        }
        code.push_str(&body);
        if self.current_is_async {
            code.push_str("  tsp_return_value = tsp_async_return(tsp_undefined());\n");
            code.push_str("  tsp_gc_pop_roots(&root_frame);\n");
            code.push_str("  return tsp_return_value;\n");
        } else {
            code.push_str("  tsp_gc_pop_roots(&root_frame);\n");
            code.push_str("  return tsp_undefined();\n");
        }
        code.push_str("}\n");
        code
    }
}

fn strip_runtime_include(source: &str) -> String {
    source
        .lines()
        .filter(|line| line.trim() != "#include \"tsp_runtime.h\"")
        .collect::<Vec<_>>()
        .join("\n")
}
