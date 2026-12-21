//! Native LLVM IR code emission for the TSP language.
//!
//! The emitter consumes the target-independent MIR produced by [`crate::mir`]
//! and emits portable LLVM IR (`.ll` text using opaque `ptr` types). Linking
//! and machine code generation are delegated to `clang`, which handles
//! register allocation, optimization, and platform ABI lowering across
//! architectures and operating systems.
//!
//! Pipeline: macro-expanded AST -> [`crate::mir`] -> LLVM IR `.ll` text -> `clang`.
//!
//! # Representation
//!
//! Every TSP value is carried as a single 64-bit word (`i64`):
//! - integer values are unboxed signed `i64`;
//! - floats are IEEE-754 `double` bitcast to/from `i64`;
//! - booleans are `0` (`false`) or `1` (`true`);
//! - `null` and `undefined` are `0`;
//! - strings are `ptr` to NUL-terminated UTF-8 bytes cast to/from `i64`;
//! - arrays are `ptr` to `{ i64 length, i64 elements[] }` cast to/from `i64`;
//! - tagged enums are `ptr` to `{ i64 tag, i64 fields[] }` cast to/from `i64`;
//! - closures are `ptr` to `{ ptr thunk, i64 cap_count, i64 cap_cells[] }` cast to/from `i64`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use tsp::ast::SourceFile;
use tsp::{Diagnostic, Span};

use crate::mir::{
    self, MirArraySegment, MirCallArg, MirExpression, MirFunctionDecl, MirLiteral, MirMatchBody,
    MirModule, MirSpecialTest, MirStatement, MirValueKind,
};

/// Options for native code emission.
#[derive(Debug, Clone, Copy, Default)]
pub struct EmitOptions {
    pub target: tsp::CompilationTarget,
}

/// Emits portable LLVM IR for an in-memory source file.
pub fn emit_module(source: &str, path: &Path) -> Result<String, Vec<Diagnostic>> {
    emit_module_with_options(source, path, &EmitOptions::default())
}

/// Emits portable LLVM IR for an in-memory source file with options.
pub fn emit_module_with_options(
    source: &str,
    path: &Path,
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let (source_file, file_backed) = match std::fs::read_to_string(path) {
        Ok(on_disk) => {
            if on_disk != source {
                return Err(vec![Diagnostic::error_with_code(
                    Span::empty(0),
                    "project-load",
                    format!(
                        "`{}` 的磁盘内容与传入的源码不一致；为避免静默丢失相对模块导入，后端拒绝继续",
                        path.display()
                    ),
                )]);
            }
            (
                tsp::expand_project_with_target(".", path, _options.target)?,
                true,
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (tsp::expand(source)?, false),
        Err(error) => {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to read `{}`: {error}", path.display()),
            )]);
        }
    };
    if file_backed && crate::modules::has_relative_runtime_imports(&source_file) {
        let loaded = crate::modules::load_module_graph(path, source_file, _options.target)?;
        return emit_loaded_modules(&loaded, _options);
    }
    emit_source_file(&source_file, _options)
}

/// Emits portable LLVM IR for a file-backed project entry.
pub fn emit_project(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
) -> Result<String, Vec<Diagnostic>> {
    emit_project_with_options(root, entry, &EmitOptions::default())
}

/// Emits a native project for a specific compilation target.
pub fn emit_project_with_options(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let source_path = normalise_and_resolve(root.as_ref(), entry.as_ref(), entry.as_ref())?;
    let source = read_source_file(&source_path)?;
    emit_module_with_options(&source, &source_path, options)
}

fn read_source_file(path: &Path) -> Result<String, Vec<Diagnostic>> {
    std::fs::read_to_string(path).map_err(|error| {
        vec![Diagnostic::error_with_code(
            Span::empty(0),
            "project-load",
            format!("failed to read `{}`: {error}", path.display()),
        )]
    })
}

fn normalise_and_resolve(
    root: &Path,
    entry: &Path,
    original: &Path,
) -> Result<std::path::PathBuf, Vec<Diagnostic>> {
    let candidate = if entry.is_absolute() {
        entry.to_path_buf()
    } else {
        root.join(entry)
    };
    let normalised = normalise_path(&candidate);
    let file_name = normalised
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| original.to_string_lossy().into_owned());
    if !normalised.exists() {
        return Err(vec![Diagnostic::error_with_code(
            Span::empty(0),
            "project-load",
            format!("failed to read `{}`: the file does not exist", file_name),
        )]);
    }
    Ok(normalised)
}

fn emit_source_file(
    source_file: &SourceFile,
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    // Standalone native executables have no external ESM importer, so only
    // top-level side effects of the entry file are observable roots.
    let shaken = tsp::tree_shake_file(source_file, tsp::TreeShakeRoots::EntrySideEffectsOnly);
    let lower = mir::lower_unshaken(&shaken, &mir::LowerOptions::default());
    emit_lower_result(lower)
}

fn emit_loaded_modules(
    modules: &[crate::modules::LoadedModule],
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    // Shake the whole module graph before MIR lowering so dropped pure
    // modules never reach MIR or LLVM IR.
    let shaken = crate::modules::tree_shake_loaded_modules(modules);
    let lower = mir::lower_modules_unshaken(&shaken, &mir::LowerOptions::default());
    emit_lower_result(lower)
}

fn emit_lower_result(lower: mir::LowerResult) -> Result<String, Vec<Diagnostic>> {
    if !lower.diagnostics.is_empty() {
        return Err(lower.diagnostics);
    }
    let module = lower.module;
    let mut codegen = Codegen::new(&module);

    let mut emitted = String::new();
    codegen.emit_module(&mut emitted);

    if codegen.diagnostics.is_empty() {
        Ok(emitted)
    } else {
        Err(codegen.diagnostics)
    }
}

fn normalise_path(path: &Path) -> std::path::PathBuf {
    use std::path::Component;

    let mut output = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => output.push(prefix.as_os_str()),
            Component::RootDir => output.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            Component::Normal(part) => output.push(part),
        }
    }
    output
}

fn llvm_quoted_symbol(prefix: &str, name: &str) -> String {
    let mut escaped = String::with_capacity(prefix.len() + name.len() + 4);
    escaped.push_str("@\"");
    escaped.push_str(prefix);
    for byte in name.bytes() {
        match byte {
            b'"' => escaped.push_str("\\22"),
            b'\\' => escaped.push_str("\\5C"),
            0x20..=0x7E => escaped.push(byte as char),
            _ => escaped.push_str(&format!("\\{:02X}", byte)),
        }
    }
    escaped.push('"');
    escaped
}

fn user_fn_symbol(name: &str) -> String {
    llvm_quoted_symbol("tsp_fn_", name)
}

fn user_thunk_symbol(name: &str) -> String {
    llvm_quoted_symbol("tsp_thunk_", name)
}

fn user_closure_symbol(name: &str) -> String {
    llvm_quoted_symbol("tsp_closure_", name)
}

fn user_global_symbol(name: &str) -> String {
    llvm_quoted_symbol("tsp_global_", name)
}

fn user_vtable_symbol(name: &str) -> String {
    llvm_quoted_symbol("tsp_vtable_", name)
}

fn mir_kind_code(kind: MirValueKind) -> i64 {
    match kind {
        MirValueKind::Unknown => 0,
        MirValueKind::Int => 1,
        MirValueKind::Float => 3,
        MirValueKind::String => 2,
        MirValueKind::Boolean => 4,
        MirValueKind::Array => 5,
        MirValueKind::Null => 6,
        MirValueKind::Undefined => 7,
    }
}

/// Interned read-only NUL-terminated UTF-8 string constants emitted as private
/// LLVM global constants.
#[derive(Debug, Default)]
struct StringTable {
    by_value: BTreeMap<String, String>,
    entries: Vec<(String, Vec<u8>)>,
}

impl StringTable {
    fn intern(&mut self, value: &str) -> String {
        if let Some(existing) = self.by_value.get(value) {
            return existing.clone();
        }
        let symbol = format!("@.str.{}", self.entries.len());
        self.by_value.insert(value.to_owned(), symbol.clone());
        self.entries
            .push((symbol.clone(), value.as_bytes().to_vec()));
        symbol
    }

    fn emit(&self, out: &mut String) {
        out.push_str("\n; Module string constants\n");
        for (symbol, bytes) in &self.entries {
            let len = bytes.len() + 1;
            out.push_str(&format!(
                "{symbol} = private unnamed_addr constant [{len} x i8] c\""
            ));
            for &byte in bytes {
                match byte {
                    b'"' => out.push_str("\\22"),
                    b'\\' => out.push_str("\\5C"),
                    0x20..=0x7E => out.push(byte as char),
                    _ => out.push_str(&format!("\\{:02X}", byte)),
                }
            }
            out.push_str("\\00\"\n");
        }
        for index in (0..self.entries.len()).rev() {
            let symbol = &self.entries[index].0;
            let next = if index + 1 < self.entries.len() {
                format!("@.tsp_module_string_node_{}", index + 1)
            } else {
                "null".to_owned()
            };
            out.push_str(&format!(
                "@.tsp_module_string_node_{index} = private constant {{ ptr, ptr }} {{ ptr {symbol}, ptr {next} }}\n"
            ));
        }
        let head = if self.entries.is_empty() {
            "null".to_owned()
        } else {
            "@.tsp_module_string_node_0".to_owned()
        };
        out.push_str(&format!(
            "@.tsp_module_strings = private global ptr {head}\n"
        ));
    }
}

/// Control-flow labels of an enclosing loop.
#[derive(Debug, Clone)]
struct LoopLabels {
    continue_target: String,
    break_target: String,
}

/// Context of an enclosing `match` expression so `MatchYield` inside a block
/// arm stores into `result_slot` and branches to `end_label`.
#[derive(Debug, Clone)]
struct MatchContext {
    result_slot: String,
    end_label: String,
}

/// Per-function IR builder state.
#[derive(Debug, Default)]
struct FunctionBuilder {
    /// Generator iterator frame fields: local name -> word offset from the
    /// iterator object. Reads/writes of these names load/store the heap frame.
    gen_fields: BTreeMap<String, usize>,
    /// Parameters in declaration order: `(name, alloca_name, is_boxed)`.
    param_allocas: Vec<(String, String, bool)>,
    /// Captured outer variables from `%env`: `(name, alloca_name)`. Always boxed.
    capture_allocas: Vec<(String, String)>,
    /// Named locals mapped to `(alloca_name, is_boxed)`.
    locals: BTreeMap<String, (String, bool)>,
    /// Non-parameter, non-capture locals in deterministic allocation order.
    local_order: Vec<(String, bool)>,
    /// Variables in this function that must be heap-boxed into 8-byte cells
    /// because nested closures capture them.
    boxed_names: BTreeSet<String>,
    /// Anonymous `alloca i64` slots (`%slot_N`) for multi-branch expressions.
    temp_allocas: Vec<String>,
    /// Largest indirect-call argument array needed in this function; allocated
    /// once in `entry:` as `%call_argv = alloca [N x i64]` so loops never grow
    /// the stack.
    max_indirect_argc: usize,
    /// Emitted instructions after the `entry:` prologue.
    body: String,
    next_reg: usize,
    next_label: usize,
    terminated: bool,
}

impl FunctionBuilder {
    fn new(boxed_names: BTreeSet<String>) -> Self {
        Self {
            boxed_names,
            ..Self::default()
        }
    }

    fn fresh_reg(&mut self) -> String {
        self.next_reg += 1;
        format!("%v{}", self.next_reg)
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        self.next_label += 1;
        format!("{prefix}_{}", self.next_label)
    }

    fn declare_param(&mut self, name: &str) {
        let is_boxed = self.boxed_names.contains(name);
        let ptr_name = format!("%local_{}", self.locals.len());
        self.locals
            .insert(name.to_owned(), (ptr_name.clone(), is_boxed));
        self.param_allocas
            .push((name.to_owned(), ptr_name, is_boxed));
    }

    fn declare_capture(&mut self, name: &str) {
        let ptr_name = format!("%local_{}", self.locals.len());
        // Captures always arrive as heap-allocated 8-byte cell pointers.
        self.locals
            .insert(name.to_owned(), (ptr_name.clone(), true));
        self.capture_allocas.push((name.to_owned(), ptr_name));
    }

    fn has_local(&self, name: &str) -> bool {
        self.locals.contains_key(name)
    }

    fn ensure_local(&mut self, name: &str) -> (String, bool) {
        if let Some(existing) = self.locals.get(name) {
            return existing.clone();
        }
        let is_boxed = self.boxed_names.contains(name);
        let ptr_name = format!("%local_{}", self.locals.len());
        self.locals
            .insert(name.to_owned(), (ptr_name.clone(), is_boxed));
        self.local_order.push((ptr_name.clone(), is_boxed));
        (ptr_name, is_boxed)
    }

    fn alloc_slot(&mut self) -> String {
        let slot = format!("%slot_{}", self.temp_allocas.len());
        self.temp_allocas.push(slot.clone());
        slot
    }

    fn push_inst(&mut self, line: &str) {
        if !self.terminated {
            self.body.push_str("  ");
            self.body.push_str(line);
            self.body.push('\n');
        }
    }

    fn emit_br(&mut self, target: &str) {
        if !self.terminated {
            self.body.push_str(&format!("  br label %{target}\n"));
            self.terminated = true;
        }
    }

    fn emit_cond_br(&mut self, cond_i1: &str, when_true: &str, when_false: &str) {
        if !self.terminated {
            self.body.push_str(&format!(
                "  br i1 {cond_i1}, label %{when_true}, label %{when_false}\n"
            ));
            self.terminated = true;
        }
    }

    fn emit_ret(&mut self, val: &str) {
        if !self.terminated {
            self.body.push_str(&format!("  ret i64 {val}\n"));
            self.terminated = true;
        }
    }

    fn emit_label(&mut self, label: &str) {
        if !self.terminated {
            self.body.push_str(&format!("  br label %{label}\n"));
        }
        self.body.push_str(&format!("{label}:\n"));
        self.terminated = false;
    }

    fn finish(mut self, header: &str) -> String {
        if !self.terminated {
            self.body.push_str("  ret i64 0\n");
        }
        let mut out = String::new();
        out.push_str(header);
        out.push_str(" {\nentry:\n");
        for (index, (_name, ptr_name, is_boxed)) in self.param_allocas.iter().enumerate() {
            if *is_boxed {
                out.push_str(&format!("  {ptr_name} = alloca ptr\n"));
                out.push_str(&format!("  %pcell_{index} = call ptr @tsp_alloc(i64 8)\n"));
                out.push_str(&format!("  store i64 %arg{index}, ptr %pcell_{index}\n"));
                out.push_str(&format!("  store ptr %pcell_{index}, ptr {ptr_name}\n"));
            } else {
                out.push_str(&format!("  {ptr_name} = alloca i64\n"));
                out.push_str(&format!("  store i64 %arg{index}, ptr {ptr_name}\n"));
            }
        }
        for (index, (_name, ptr_name)) in self.capture_allocas.iter().enumerate() {
            let env_offset = 2 + index;
            out.push_str(&format!("  {ptr_name} = alloca ptr\n"));
            out.push_str(&format!(
                "  %cap_gep_{index} = getelementptr inbounds i64, ptr %env, i64 {env_offset}\n"
            ));
            out.push_str(&format!(
                "  %cap_word_{index} = load i64, ptr %cap_gep_{index}\n"
            ));
            out.push_str(&format!(
                "  %cap_ptr_{index} = inttoptr i64 %cap_word_{index} to ptr\n"
            ));
            out.push_str(&format!("  store ptr %cap_ptr_{index}, ptr {ptr_name}\n"));
        }
        for (index, (ptr_name, is_boxed)) in self.local_order.iter().enumerate() {
            if *is_boxed {
                out.push_str(&format!("  {ptr_name} = alloca ptr\n"));
                out.push_str(&format!("  %lcell_{index} = call ptr @tsp_alloc(i64 8)\n"));
                out.push_str(&format!("  store i64 0, ptr %lcell_{index}\n"));
                out.push_str(&format!("  store ptr %lcell_{index}, ptr {ptr_name}\n"));
            } else {
                out.push_str(&format!("  {ptr_name} = alloca i64\n"));
                out.push_str(&format!("  store i64 0, ptr {ptr_name}\n"));
            }
        }
        for slot in &self.temp_allocas {
            out.push_str(&format!("  {slot} = alloca i64\n"));
            out.push_str(&format!("  store i64 0, ptr {slot}\n"));
        }
        if self.max_indirect_argc > 0 {
            out.push_str(&format!(
                "  %call_argv = alloca [{} x i64]\n",
                self.max_indirect_argc
            ));
        }
        out.push_str(&self.body);
        out.push_str("}\n\n");
        out
    }
}

/// Emits portable LLVM IR for a lowered [`MirModule`].
struct Codegen<'a> {
    module: &'a MirModule,
    strings: StringTable,
    console_aliases: BTreeSet<String>,
    declared_functions: BTreeSet<String>,
    diagnostics: Vec<Diagnostic>,
    fn_ctx: FunctionBuilder,
    loop_labels: Vec<LoopLabels>,
    match_contexts: Vec<MatchContext>,
    in_async_fn: bool,
    reject_targets: Vec<String>,
    finally_stack: Vec<Vec<MirStatement>>,
}

impl<'a> Codegen<'a> {
    fn new(module: &'a MirModule) -> Self {
        Self {
            module,
            strings: StringTable::default(),
            console_aliases: BTreeSet::new(),
            declared_functions: BTreeSet::new(),
            diagnostics: Vec::new(),
            fn_ctx: FunctionBuilder::default(),
            loop_labels: Vec::new(),
            match_contexts: Vec::new(),
            in_async_fn: false,
            reject_targets: Vec::new(),
            finally_stack: Vec::new(),
        }
    }

    fn unsupported(&mut self, feature: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            Span::empty(0),
            "backend-unsupported",
            format!("原生后端暂不支持{}", feature.into()),
        ));
    }

    fn emit_module(&mut self, out: &mut String) {
        self.collect_console_aliases(&self.module.statements);
        for statement in &self.module.statements {
            if let MirStatement::FunctionDecl(function) = statement {
                self.declared_functions.insert(function.name.clone());
            }
        }

        out.push_str("; ModuleID = 'tsp_module'\n\n");
        out.push_str(&crate::runtime::runtime_helpers());
        out.push('\n');

        if !self.module.globals.is_empty() {
            out.push_str("; Module globals\n");
            for name in &self.module.globals {
                let sym = user_global_symbol(name);
                out.push_str(&format!("{sym} = internal global i64 0\n"));
            }
            out.push('\n');
        }

        self.emit_class_tables(out);

        let mut functions_ir = String::new();
        for statement in &self.module.statements {
            if let MirStatement::FunctionDecl(function) = statement {
                self.emit_function(&mut functions_ir, function);
            }
        }

        self.fn_ctx = FunctionBuilder::new(self.module.top_level_boxed_locals.clone());
        self.loop_labels.clear();
        self.match_contexts.clear();
        self.in_async_fn = false;
        self.reject_targets.clear();
        self.finally_stack.clear();
        let top_reject = self.fn_ctx.fresh_label("top_reject");
        self.reject_targets.push(top_reject.clone());
        self.emit_statements(&self.module.statements);
        if !self.fn_ctx.terminated {
            self.fn_ctx.emit_ret("0");
        }
        self.fn_ctx.emit_label(&top_reject);
        self.fn_ctx
            .push_inst("store i64 0, ptr @.tsp_rejected_flag");
        self.fn_ctx.emit_ret("0");
        self.reject_targets.pop();
        let main_fn = std::mem::take(&mut self.fn_ctx).finish("define i64 @tsp_main()");

        self.strings.emit(out);
        out.push('\n');
        out.push_str(&functions_ir);
        out.push_str(&main_fn);
    }

    fn emit_class_tables(&self, out: &mut String) {
        out.push_str("; Class vtables, hierarchy, interface table and RTTI descriptors\n");
        let table_len = self.module.classes.len().max(1) + 1;
        let mut parents = vec![0i64; table_len];
        let mut class_vtables = vec!["ptr null".to_owned(); table_len];
        let mut hashable_eq_slots = vec!["i64 -1".to_owned(); table_len];
        let mut hashable_hash_slots = vec!["i64 -1".to_owned(); table_len];
        for cls in &self.module.classes {
            if (cls.class_id as usize) < parents.len() {
                parents[cls.class_id as usize] = cls.parent_id;
                class_vtables[cls.class_id as usize] =
                    format!("ptr {}", user_vtable_symbol(&cls.name));
                hashable_eq_slots[cls.class_id as usize] = format!("i64 {}", cls.hashable_eq_slot);
                hashable_hash_slots[cls.class_id as usize] =
                    format!("i64 {}", cls.hashable_hash_slot);
            }
            let vtable_sym = user_vtable_symbol(&cls.name);
            if cls.vtable_methods.is_empty() {
                out.push_str(&format!(
                    "{vtable_sym} = private constant [1 x ptr] [ ptr null ]\n"
                ));
            } else {
                let entries = cls
                    .vtable_methods
                    .iter()
                    .map(|fn_name| format!("ptr {}", user_thunk_symbol(fn_name)))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "{vtable_sym} = private constant [{} x ptr] [ {entries} ]\n",
                    cls.vtable_methods.len()
                ));
            }
        }
        let parent_entries = parents
            .iter()
            .map(|p| format!("i64 {p}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "@.tsp_class_parents = private constant [{table_len} x i64] [ {parent_entries} ]\n"
        ));
        out.push_str(&format!(
            "@.tsp_class_table_len = private constant i64 {table_len}\n"
        ));
        out.push_str(&format!(
            "@.tsp_class_vtables = private constant [{table_len} x ptr] [ {} ]\n",
            class_vtables.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_hashable_eq_slots = private constant [{table_len} x i64] [ {} ]\n",
            hashable_eq_slots.join(", ")
        ));
        out.push_str(&format!(
            "@.tsp_class_hashable_hash_slots = private constant [{table_len} x i64] [ {} ]\n",
            hashable_hash_slots.join(", ")
        ));
        let mut pairs: Vec<(i64, i64)> = Vec::new();
        for cls in &self.module.classes {
            for &iface in &cls.interfaces {
                if !pairs.contains(&(cls.class_id, iface)) {
                    pairs.push((cls.class_id, iface));
                }
            }
        }
        let pair_count = pairs.len();
        if pairs.is_empty() {
            out.push_str("@.tsp_iface_pairs = private constant [1 x i64] [ i64 0 ]\n");
        } else {
            let entries = pairs
                .iter()
                .flat_map(|(cid, iid)| [format!("i64 {cid}"), format!("i64 {iid}")])
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "@.tsp_iface_pairs = private constant [{} x i64] [ {entries} ]\n",
                pairs.len() * 2
            ));
        }

        // Static RTTI type descriptor constants.
        for (index, desc) in self.module.type_descs.iter().enumerate() {
            let (kind, id, args): (i64, i64, &[usize]) = match desc {
                mir::MirTypeDesc::Primitive(code) => (0, *code, &[]),
                mir::MirTypeDesc::Class { id, args } => (1, *id, args),
                mir::MirTypeDesc::Interface { id, args } => (2, *id, args),
                mir::MirTypeDesc::Union(args) => (3, 0, args),
                mir::MirTypeDesc::Intersection(args) => (4, 0, args),
                mir::MirTypeDesc::Array(child) => {
                    out.push_str(&format!(
                        "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 5, i64 0, i64 1, ptr @.tsp_td_args_{index} }}\n"
                    ));
                    out.push_str(&format!(
                        "@.tsp_td_args_{index} = private constant [1 x ptr] [ ptr @.tsp_td_{child} ]\n"
                    ));
                    continue;
                }
                mir::MirTypeDesc::Tuple(args) => (6, 0, args),
            };
            if args.is_empty() {
                out.push_str(&format!(
                    "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 {kind}, i64 {id}, i64 0, ptr null }}\n"
                ));
            } else {
                let entries = args
                    .iter()
                    .map(|child| format!("ptr @.tsp_td_{child}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "@.tsp_td_args_{index} = private constant [{} x ptr] [ {entries} ]\n",
                    args.len()
                ));
                out.push_str(&format!(
                    "@.tsp_td_{index} = private constant {{ i64, i64, i64, ptr }} {{ i64 {kind}, i64 {id}, i64 {}, ptr @.tsp_td_args_{index} }}\n",
                    args.len()
                ));
            }
        }
        out.push('\n');

        let rtti = r#"
define internal i64 @tsp_is_heap_ptr(i64 %w) {
entry:
  %zero = icmp eq i64 %w, 0
  br i1 %zero, label %no, label %scan_init
scan_init:
  %cnt = load i64, ptr @.tsp_alloc_count
  %tab = load ptr, ptr @.tsp_alloc_table
  br label %loop
loop:
  %i = phi i64 [ 0, %scan_init ], [ %ni, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %no, label %body
body:
  %slot = getelementptr inbounds ptr, ptr %tab, i64 %i
  %p = load ptr, ptr %slot
  %pw = ptrtoint ptr %p to i64
  %eq = icmp eq i64 %pw, %w
  br i1 %eq, label %yes, label %next
next:
  %ni = add i64 %i, 1
  br label %loop
yes:
  ret i64 1
no:
  ret i64 0
}

define internal i64 @tsp_instanceof(i64 %obj_word, i64 %target_id) {
entry:
  %is_null = icmp eq i64 %obj_word, 0
  br i1 %is_null, label %ret_false, label %check_ptr
check_ptr:
  %is_heap = call i64 @tsp_is_heap_ptr(i64 %obj_word)
  %not_heap = icmp eq i64 %is_heap, 0
  br i1 %not_heap, label %ret_false, label %read_cid
read_cid:
  %obj_ptr = inttoptr i64 %obj_word to ptr
  %init_cid = load i64, ptr %obj_ptr
  br label %loop
loop:
  %cid = phi i64 [ %init_cid, %read_cid ], [ %parent_cid, %next ]
  %valid = icmp sgt i64 %cid, 0
  %in_bounds = icmp slt i64 %cid, @@CLASS_LEN@@
  %ok = and i1 %valid, %in_bounds
  br i1 %ok, label %check, label %ret_false
check:
  %eq = icmp eq i64 %cid, %target_id
  br i1 %eq, label %ret_true, label %next
next:
  %p_slot = getelementptr inbounds i64, ptr @.tsp_class_parents, i64 %cid
  %parent_cid = load i64, ptr %p_slot
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_class_implements(i64 %cid, i64 %iface) {
entry:
  br label %outer
outer:
  %cur = phi i64 [ %cid, %entry ], [ %parent, %next_parent ]
  %valid = icmp sgt i64 %cur, 0
  %inb = icmp slt i64 %cur, @@CLASS_LEN@@
  %ok = and i1 %valid, %inb
  br i1 %ok, label %scan_start, label %ret_false
scan_start:
  br label %scan
scan:
  %i = phi i64 [ 0, %scan_start ], [ %inext, %scan_next ]
  %done = icmp sge i64 %i, @@PAIR_COUNT@@
  br i1 %done, label %next_parent, label %check
check:
  %even = mul i64 %i, 2
  %cslot = getelementptr inbounds i64, ptr @.tsp_iface_pairs, i64 %even
  %ccid = load i64, ptr %cslot
  %eqc = icmp eq i64 %ccid, %cur
  br i1 %eqc, label %check_iface, label %scan_next
check_iface:
  %ispan = add i64 %even, 1
  %islot = getelementptr inbounds i64, ptr @.tsp_iface_pairs, i64 %ispan
  %iid = load i64, ptr %islot
  %eqi = icmp eq i64 %iid, %iface
  br i1 %eqi, label %ret_true, label %scan_next
scan_next:
  %inext = add i64 %i, 1
  br label %scan
next_parent:
  %pslot = getelementptr inbounds i64, ptr @.tsp_class_parents, i64 %cur
  %parent = load i64, ptr %pslot
  br label %outer
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

@.tsp_obj_types = internal global ptr null
@.tsp_obj_types_count = internal global i64 0
@.tsp_obj_types_cap = internal global i64 0

define internal void @tsp_set_type_desc(i64 %obj, ptr %desc) {
entry:
  %cnt = load i64, ptr @.tsp_obj_types_count
  %tab = load ptr, ptr @.tsp_obj_types
  br label %scan
scan:
  %i = phi i64 [ 0, %entry ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %append, label %check
check:
  %off = mul i64 %i, 2
  %oslot = getelementptr inbounds i64, ptr %tab, i64 %off
  %oval = load i64, ptr %oslot
  %eq = icmp eq i64 %oval, %obj
  br i1 %eq, label %update, label %next
update:
  %doff = add i64 %off, 1
  %dslot = getelementptr inbounds i64, ptr %tab, i64 %doff
  store ptr %desc, ptr %dslot
  ret void
next:
  %inext = add i64 %i, 1
  br label %scan
append:
  %cap = load i64, ptr @.tsp_obj_types_cap
  %grow = icmp sge i64 %cnt, %cap
  br i1 %grow, label %growbb, label %store
growbb:
  %cap2 = mul i64 %cap, 2
  %newcap = add i64 %cap2, 32
  %oldtab = load ptr, ptr @.tsp_obj_types
  %bytes = mul i64 %newcap, 16
  %newtab = call ptr @tsp_realloc(ptr %oldtab, i64 %bytes)
  store ptr %newtab, ptr @.tsp_obj_types
  store i64 %newcap, ptr @.tsp_obj_types_cap
  br label %store
store:
  %tab2 = load ptr, ptr @.tsp_obj_types
  %off2 = mul i64 %cnt, 2
  %oslot2 = getelementptr inbounds i64, ptr %tab2, i64 %off2
  store i64 %obj, ptr %oslot2
  %doff2 = add i64 %off2, 1
  %dslot2 = getelementptr inbounds i64, ptr %tab2, i64 %doff2
  store ptr %desc, ptr %dslot2
  %ncount = add i64 %cnt, 1
  store i64 %ncount, ptr @.tsp_obj_types_count
  ret void
}

define internal ptr @tsp_get_type_desc(i64 %obj) {
entry:
  %cnt = load i64, ptr @.tsp_obj_types_count
  %tab = load ptr, ptr @.tsp_obj_types
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %inext, %next ]
  %done = icmp sge i64 %i, %cnt
  br i1 %done, label %ret_null, label %check
check:
  %off = mul i64 %i, 2
  %oslot = getelementptr inbounds i64, ptr %tab, i64 %off
  %oval = load i64, ptr %oslot
  %eq = icmp eq i64 %oval, %obj
  br i1 %eq, label %found, label %next
found:
  %doff = add i64 %off, 1
  %dslot = getelementptr inbounds i64, ptr %tab, i64 %doff
  %d = load ptr, ptr %dslot
  ret ptr %d
next:
  %inext = add i64 %i, 1
  br label %loop
ret_null:
  ret ptr null
}

define internal i64 @tsp_get_type_arg(i64 %obj, i64 %index) {
entry:
  %desc = call ptr @tsp_get_type_desc(i64 %obj)
  %is_null = icmp eq ptr %desc, null
  br i1 %is_null, label %ret_zero, label %read
read:
  %cslot = getelementptr inbounds i64, ptr %desc, i64 2
  %cnt = load i64, ptr %cslot
  %neg = icmp slt i64 %index, 0
  %oob = icmp sge i64 %index, %cnt
  %bad = or i1 %neg, %oob
  br i1 %bad, label %ret_zero, label %get
get:
  %aslot = getelementptr inbounds i64, ptr %desc, i64 3
  %args = load ptr, ptr %aslot
  %slot = getelementptr inbounds i64, ptr %args, i64 %index
  %child = load ptr, ptr %slot
  %out = ptrtoint ptr %child to i64
  ret i64 %out
ret_zero:
  ret i64 0
}

define internal ptr @tsp_make_type_desc(i64 %kind, i64 %id, i64 %count, ptr %args_words) {
entry:
  %d = call ptr @tsp_alloc(i64 32)
  store i64 %kind, ptr %d
  %idslot = getelementptr inbounds i64, ptr %d, i64 1
  store i64 %id, ptr %idslot
  %cslot = getelementptr inbounds i64, ptr %d, i64 2
  store i64 %count, ptr %cslot
  %aslot = getelementptr inbounds i64, ptr %d, i64 3
  %has_args = icmp sgt i64 %count, 0
  br i1 %has_args, label %copy, label %empty
copy:
  %bytes = mul i64 %count, 8
  %arr = call ptr @tsp_alloc(i64 %bytes)
  call void @llvm.memcpy.p0.p0.i64(ptr %arr, ptr %args_words, i64 %bytes, i1 false)
  store ptr %arr, ptr %aslot
  ret ptr %d
empty:
  store ptr null, ptr %aslot
  ret ptr %d
}

define internal ptr @tsp_make_class_desc(i64 %id, i64 %count, ptr %args_words) {
entry:
  %d = call ptr @tsp_make_type_desc(i64 1, i64 %id, i64 %count, ptr %args_words)
  ret ptr %d
}

define internal i64 @tsp_type_desc_equal(ptr %a, ptr %b) {
entry:
  %same = icmp eq ptr %a, %b
  br i1 %same, label %ret_true, label %non_null
non_null:
  %an = icmp eq ptr %a, null
  %bn = icmp eq ptr %b, null
  %anyn = or i1 %an, %bn
  br i1 %anyn, label %ret_false, label %compare
compare:
  %ka = load i64, ptr %a
  %kb = load i64, ptr %b
  %keq = icmp eq i64 %ka, %kb
  br i1 %keq, label %cmp_id, label %ret_false
cmp_id:
  %a1 = getelementptr inbounds i64, ptr %a, i64 1
  %b1 = getelementptr inbounds i64, ptr %b, i64 1
  %ia = load i64, ptr %a1
  %ib = load i64, ptr %b1
  %ieq = icmp eq i64 %ia, %ib
  br i1 %ieq, label %cmp_cnt, label %ret_false
cmp_cnt:
  %a2 = getelementptr inbounds i64, ptr %a, i64 2
  %b2 = getelementptr inbounds i64, ptr %b, i64 2
  %ca = load i64, ptr %a2
  %cb = load i64, ptr %b2
  %ceq = icmp eq i64 %ca, %cb
  br i1 %ceq, label %cmp_args, label %ret_false
cmp_args:
  %zero = icmp sle i64 %ca, 0
  br i1 %zero, label %ret_true, label %loop_start
loop_start:
  %a3 = getelementptr inbounds i64, ptr %a, i64 3
  %b3 = getelementptr inbounds i64, ptr %b, i64 3
  %aa = load ptr, ptr %a3
  %ab = load ptr, ptr %b3
  br label %loop
loop:
  %i = phi i64 [ 0, %loop_start ], [ %inext, %next ]
  %done = icmp sge i64 %i, %ca
  br i1 %done, label %ret_true, label %body
body:
  %as = getelementptr inbounds i64, ptr %aa, i64 %i
  %bs = getelementptr inbounds i64, ptr %ab, i64 %i
  %childa = load ptr, ptr %as
  %childb = load ptr, ptr %bs
  %eq = call i64 @tsp_type_desc_equal(ptr %childa, ptr %childb)
  %ok = icmp ne i64 %eq, 0
  br i1 %ok, label %next, label %ret_false
next:
  %inext = add i64 %i, 1
  br label %loop
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}

define internal i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %desc) {
entry:
  %is_null = icmp eq ptr %desc, null
  br i1 %is_null, label %ret_false, label %dispatch
dispatch:
  %kind = load i64, ptr %desc
  %idslot = getelementptr inbounds i64, ptr %desc, i64 1
  %id = load i64, ptr %idslot
  %cslot = getelementptr inbounds i64, ptr %desc, i64 2
  %cnt = load i64, ptr %cslot
  %aslot = getelementptr inbounds i64, ptr %desc, i64 3
  %args = load ptr, ptr %aslot
  %is_prim = icmp eq i64 %kind, 0
  br i1 %is_prim, label %prim, label %check_class
prim:
  %is_obj = icmp eq i64 %id, 11
  br i1 %is_obj, label %prim_obj, label %prim_cmp
prim_cmp:
  %eq = icmp eq i64 %id, %val_kind
  %r0 = zext i1 %eq to i64
  ret i64 %r0
prim_obj:
  %nonzero = icmp ne i64 %val, 0
  %not_prim = icmp eq i64 %val_kind, 0
  %is_arr = icmp eq i64 %val_kind, 5
  %is_objk = icmp eq i64 %val_kind, 11
  %ok1 = or i1 %not_prim, %is_arr
  %ok2 = or i1 %ok1, %is_objk
  %ok3 = and i1 %nonzero, %ok2
  %r1 = zext i1 %ok3 to i64
  ret i64 %r1
check_class:
  %is_class = icmp eq i64 %kind, 1
  br i1 %is_class, label %class_ent, label %check_iface
class_ent:
  %vk_bad = icmp ne i64 %val_kind, 0
  br i1 %vk_bad, label %ret_false, label %class_zero
class_zero:
  %vz = icmp eq i64 %val, 0
  br i1 %vz, label %ret_false, label %class_match
class_match:
  %ins = call i64 @tsp_instanceof(i64 %val, i64 %id)
  %okc = icmp ne i64 %ins, 0
  br i1 %okc, label %class_args, label %ret_false
class_args:
  %noargs = icmp sle i64 %cnt, 0
  br i1 %noargs, label %ret_true, label %class_desc
class_desc:
  %odesc = call ptr @tsp_get_type_desc(i64 %val)
  %odesc_null = icmp eq ptr %odesc, null
  br i1 %odesc_null, label %ret_false, label %class_cmp
class_cmp:
  %eqd = call i64 @tsp_type_desc_equal(ptr %desc, ptr %odesc)
  ret i64 %eqd
check_iface:
  %is_iface = icmp eq i64 %kind, 2
  br i1 %is_iface, label %iface_ent, label %check_union
iface_ent:
  %ivk_bad = icmp ne i64 %val_kind, 0
  br i1 %ivk_bad, label %ret_false, label %iface_zero
iface_zero:
  %ivz = icmp eq i64 %val, 0
  br i1 %ivz, label %ret_false, label %iface_match
iface_match:
  %ifheap = call i64 @tsp_is_heap_ptr(i64 %val)
  %ifbad = icmp eq i64 %ifheap, 0
  br i1 %ifbad, label %ret_false, label %iface_read
iface_read:
  %iptr = inttoptr i64 %val to ptr
  %cid = load i64, ptr %iptr
  %res = call i64 @tsp_class_implements(i64 %cid, i64 %id)
  ret i64 %res
check_union:
  %is_union = icmp eq i64 %kind, 3
  br i1 %is_union, label %union_ent, label %check_inter
union_ent:
  %uzero = icmp sle i64 %cnt, 0
  br i1 %uzero, label %ret_false, label %union_start
union_start:
  br label %union_loop
union_loop:
  %ui = phi i64 [ 0, %union_start ], [ %uinext, %union_next ]
  %udone = icmp sge i64 %ui, %cnt
  br i1 %udone, label %ret_false, label %union_body
union_body:
  %uslot = getelementptr inbounds i64, ptr %args, i64 %ui
  %uchild = load ptr, ptr %uslot
  %ur = call i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %uchild)
  %uok = icmp ne i64 %ur, 0
  br i1 %uok, label %ret_true, label %union_next
union_next:
  %uinext = add i64 %ui, 1
  br label %union_loop
check_inter:
  %is_inter = icmp eq i64 %kind, 4
  br i1 %is_inter, label %inter_ent, label %check_array
inter_ent:
  %izero = icmp sle i64 %cnt, 0
  br i1 %izero, label %ret_true, label %inter_start
inter_start:
  br label %inter_loop
inter_loop:
  %ii = phi i64 [ 0, %inter_start ], [ %iinext, %inter_next ]
  %idone = icmp sge i64 %ii, %cnt
  br i1 %idone, label %ret_true, label %inter_body
inter_body:
  %islot = getelementptr inbounds i64, ptr %args, i64 %ii
  %ichild = load ptr, ptr %islot
  %ir = call i64 @tsp_instanceof_desc(i64 %val, i64 %val_kind, ptr %ichild)
  %iok = icmp ne i64 %ir, 0
  br i1 %iok, label %inter_next, label %ret_false
inter_next:
  %iinext = add i64 %ii, 1
  br label %inter_loop
check_array:
  %is_arrk = icmp eq i64 %kind, 5
  %is_tupk = icmp eq i64 %kind, 6
  %arrlike = or i1 %is_arrk, %is_tupk
  br i1 %arrlike, label %array_ent, label %ret_false
array_ent:
  %vk_arr = icmp eq i64 %val_kind, 5
  %arr_ok = icmp eq i64 %val_kind, 0
  %maybe = or i1 %vk_arr, %arr_ok
  br i1 %maybe, label %array_truecheck, label %ret_false
array_truecheck:
  %nz = icmp ne i64 %val, 0
  %r2 = zext i1 %vk_arr to i64
  %r3 = zext i1 %nz to i64
  %both = and i1 %vk_arr, %nz
  %r4 = zext i1 %both to i64
  ret i64 %r4
ret_true:
  ret i64 1
ret_false:
  ret i64 0
}
"#;
        let rendered = rtti
            .replace("@@CLASS_LEN@@", &table_len.to_string())
            .replace("@@PAIR_COUNT@@", &pair_count.to_string());
        out.push_str(&rendered);
        out.push('\n');
    }

    fn collect_console_aliases(&mut self, statements: &[MirStatement]) {
        for statement in statements {
            match statement {
                MirStatement::Import {
                    module,
                    alias: Some(alias),
                } if module == "std/process" => {
                    self.console_aliases.insert(alias.clone());
                }
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    self.collect_console_aliases(then_branch);
                    if let Some(branch) = else_branch {
                        self.collect_console_aliases(branch);
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => self.collect_console_aliases(body),
                MirStatement::Try {
                    body,
                    catches,
                    finally_body,
                } => {
                    self.collect_console_aliases(body);
                    for c in catches {
                        self.collect_console_aliases(&c.body);
                    }
                    if let Some(fin) = finally_body {
                        self.collect_console_aliases(fin);
                    }
                }
                MirStatement::FunctionDecl(function) => {
                    self.collect_console_aliases(&function.body);
                }
                _ => {}
            }
        }
    }

    fn emit_function(&mut self, out: &mut String, function: &MirFunctionDecl) {
        self.fn_ctx = FunctionBuilder::new(function.boxed_locals.clone());
        self.fn_ctx.gen_fields = self
            .module
            .generator_field_maps
            .get(&function.name)
            .cloned()
            .unwrap_or_default();
        self.loop_labels.clear();
        self.match_contexts.clear();
        self.in_async_fn = function.is_async;
        self.reject_targets.clear();
        self.finally_stack.clear();
        for parameter in &function.parameters {
            self.fn_ctx.declare_param(parameter);
        }
        for type_param in &function.type_parameters {
            self.fn_ctx.declare_param(&format!("$type${type_param}"));
        }
        for capture in &function.captures {
            if !self.fn_ctx.has_local(capture) {
                self.fn_ctx.declare_capture(capture);
            }
        }
        if function.is_async {
            let async_reject = self.fn_ctx.fresh_label("async_reject");
            self.reject_targets.push(async_reject.clone());
            self.emit_statements(&function.body);
            if !self.fn_ctx.terminated {
                let p = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{p} = call i64 @tsp_promise_resolve(i64 0)"));
                self.fn_ctx.emit_ret(&p);
            }
            self.fn_ctx.emit_label(&async_reject);
            self.fn_ctx
                .push_inst("store i64 0, ptr @.tsp_rejected_flag");
            let err = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{err} = load i64, ptr @.tsp_rejected_val"));
            let rej = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{rej} = call i64 @tsp_promise_reject(i64 {err})"));
            self.fn_ctx.emit_ret(&rej);
            self.reject_targets.pop();
        } else {
            self.emit_statements(&function.body);
        }

        let mut param_list = vec!["ptr %env".to_owned()];
        let total_params = function.parameters.len() + function.type_parameters.len();
        for index in 0..total_params {
            param_list.push(format!("i64 %arg{index}"));
        }
        let fn_sym = user_fn_symbol(&function.name);
        let header = format!("define internal i64 {fn_sym}({})", param_list.join(", "));
        let rendered = std::mem::take(&mut self.fn_ctx).finish(&header);
        out.push_str(&rendered);

        // Emit uniform trampoline thunk `i64(ptr %env, i64 %argc, ptr %argv)`.
        let thunk_sym = user_thunk_symbol(&function.name);
        out.push_str(&format!(
            "define internal i64 {thunk_sym}(ptr %env, i64 %argc, ptr %argv) {{\nentry:\n"
        ));
        let mut call_args = vec!["ptr %env".to_owned()];
        let fixed_count = if function.has_rest {
            function.parameters.len().saturating_sub(1)
        } else {
            function.parameters.len()
        };
        for idx in 0..fixed_count {
            out.push_str(&format!(
                "  %a{idx} = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 {idx})\n"
            ));
            call_args.push(format!("i64 %a{idx}"));
        }
        if function.has_rest {
            out.push_str(&format!(
                "  %rest_ptr = call ptr @tsp_array_from_argv(i64 %argc, ptr %argv, i64 {fixed_count})\n"
            ));
            out.push_str("  %rest_word = ptrtoint ptr %rest_ptr to i64\n");
            call_args.push("i64 %rest_word".to_owned());
        }
        for _ in 0..function.type_parameters.len() {
            call_args.push("i64 0".to_owned());
        }
        out.push_str(&format!(
            "  %res = call i64 {fn_sym}({})\n  ret i64 %res\n}}\n\n",
            call_args.join(", ")
        ));

        // Zero-capture functions get a constant closure record so passing them
        // as first-class values requires zero heap allocation.
        if function.captures.is_empty() {
            let clos_sym = user_closure_symbol(&function.name);
            out.push_str(&format!(
                "{clos_sym} = private constant {{ ptr, i64 }} {{ ptr {thunk_sym}, i64 0 }}\n\n"
            ));
        }
    }

    fn emit_statements(&mut self, statements: &[MirStatement]) {
        for statement in statements {
            if self.fn_ctx.terminated {
                if matches!(statement, MirStatement::GenLabel(_)) {
                    self.emit_statement(statement);
                    continue;
                }
                break;
            }
            self.emit_statement(statement);
        }
    }

    fn emit_statement(&mut self, statement: &MirStatement) {
        match statement {
            MirStatement::Import { .. } | MirStatement::FunctionDecl(_) => {}
            MirStatement::Let {
                name, initializer, ..
            } => {
                let val = match initializer {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                self.store_var(name, &val);
            }
            MirStatement::Assign { target, value } => match target {
                mir::MirTarget::Local { name } => {
                    let val = self.emit_expression(*value);
                    self.store_var(name, &val);
                }
                mir::MirTarget::Index { object, index } => {
                    let arr_word = self.load_var(object);
                    let idx_val = self.emit_expression(*index);
                    let val = self.emit_expression(*value);
                    self.emit_array_set(&arr_word, &idx_val, &val);
                }
            },
            MirStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let then_lbl = self.fn_ctx.fresh_label("if_then");
                let end_lbl = self.fn_ctx.fresh_label("if_end");
                match else_branch {
                    Some(branch) => {
                        let else_lbl = self.fn_ctx.fresh_label("if_else");
                        self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &else_lbl);
                        self.fn_ctx.emit_label(&then_lbl);
                        self.emit_statements(then_branch);
                        self.fn_ctx.emit_br(&end_lbl);
                        self.fn_ctx.emit_label(&else_lbl);
                        self.emit_statements(branch);
                        self.fn_ctx.emit_label(&end_lbl);
                    }
                    None => {
                        self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &end_lbl);
                        self.fn_ctx.emit_label(&then_lbl);
                        self.emit_statements(then_branch);
                        self.fn_ctx.emit_label(&end_lbl);
                    }
                }
            }
            MirStatement::While { condition, body } => {
                let top = self.fn_ctx.fresh_label("while_top");
                let body_lbl = self.fn_ctx.fresh_label("while_body");
                let update = self.fn_ctx.fresh_label("while_update");
                let end = self.fn_ctx.fresh_label("while_end");
                self.fn_ctx.emit_label(&top);
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                self.fn_ctx.emit_cond_br(&cond_i1, &body_lbl, &end);
                self.fn_ctx.emit_label(&body_lbl);
                self.loop_labels.push(LoopLabels {
                    continue_target: update.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&update);
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::DoWhile { condition, body } => {
                let top = self.fn_ctx.fresh_label("dowhile_top");
                let cond_lbl = self.fn_ctx.fresh_label("dowhile_condition");
                let end = self.fn_ctx.fresh_label("dowhile_end");
                self.fn_ctx.emit_label(&top);
                self.loop_labels.push(LoopLabels {
                    continue_target: cond_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&cond_lbl);
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                self.fn_ctx.emit_cond_br(&cond_i1, &top, &end);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::For {
                initializer,
                condition,
                update,
                body,
            } => {
                if let Some(initializer) = initializer {
                    match &**initializer {
                        mir::MirForInitializer::Variable(statement) => {
                            self.emit_statement(statement);
                        }
                        mir::MirForInitializer::Expression(expression) => {
                            let _ = self.emit_expression(*expression);
                        }
                        mir::MirForInitializer::Multiple(statements) => {
                            for statement in statements {
                                self.emit_statement(statement);
                            }
                        }
                    }
                }
                let top = self.fn_ctx.fresh_label("for_top");
                let body_lbl = self.fn_ctx.fresh_label("for_body");
                let continue_lbl = self.fn_ctx.fresh_label("for_continue");
                let end = self.fn_ctx.fresh_label("for_end");
                self.fn_ctx.emit_label(&top);
                if let Some(condition) = condition {
                    let cond_word = self.emit_expression(*condition);
                    let cond_i1 = self.is_nonzero(&cond_word);
                    self.fn_ctx.emit_cond_br(&cond_i1, &body_lbl, &end);
                } else {
                    self.fn_ctx.emit_br(&body_lbl);
                }
                self.fn_ctx.emit_label(&body_lbl);
                self.loop_labels.push(LoopLabels {
                    continue_target: continue_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();
                self.fn_ctx.emit_label(&continue_lbl);
                if let Some(update) = update {
                    let _ = self.emit_expression(*update);
                }
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::ForOf {
                item,
                iterable,
                body,
            } => {
                let iter_val = self.emit_expression(*iterable);
                let iter_slot = self.fn_ctx.alloc_slot();
                self.fn_ctx
                    .push_inst(&format!("store i64 {iter_val}, ptr {iter_slot}"));
                let idx_slot = self.fn_ctx.alloc_slot();
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {idx_slot}"));
                self.fn_ctx.ensure_local(item);

                let top = self.fn_ctx.fresh_label("forof_top");
                let body_lbl = self.fn_ctx.fresh_label("forof_body");
                let continue_lbl = self.fn_ctx.fresh_label("forof_continue");
                let end = self.fn_ctx.fresh_label("forof_end");

                self.fn_ctx.emit_label(&top);
                let arr_word = self.load_i64(&iter_slot);
                let arr_ptr = self.inttoptr(&arr_word);
                let len = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{len} = call i64 @tsp_array_length(ptr {arr_ptr})"
                ));
                let idx = self.load_i64(&idx_slot);
                let in_range = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{in_range} = icmp slt i64 {idx}, {len}"));
                self.fn_ctx.emit_cond_br(&in_range, &body_lbl, &end);

                self.fn_ctx.emit_label(&body_lbl);
                let arr_word_b = self.load_i64(&iter_slot);
                let arr_ptr_b = self.inttoptr(&arr_word_b);
                let idx_b = self.load_i64(&idx_slot);
                let elem = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{elem} = call i64 @tsp_array_index(ptr {arr_ptr_b}, i64 {idx_b})"
                ));
                self.store_var(item, &elem);
                self.loop_labels.push(LoopLabels {
                    continue_target: continue_lbl.clone(),
                    break_target: end.clone(),
                });
                self.emit_statements(body);
                self.loop_labels.pop();

                self.fn_ctx.emit_label(&continue_lbl);
                let cur_idx = self.load_i64(&idx_slot);
                let next_idx = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{next_idx} = add i64 {cur_idx}, 1"));
                self.fn_ctx
                    .push_inst(&format!("store i64 {next_idx}, ptr {idx_slot}"));
                self.fn_ctx.emit_br(&top);
                self.fn_ctx.emit_label(&end);
            }
            MirStatement::Break => match self.loop_labels.last() {
                Some(labels) => {
                    let target = labels.break_target.clone();
                    self.fn_ctx.emit_br(&target);
                }
                None => self.unsupported("循环外的 `break`"),
            },
            MirStatement::Continue => match self.loop_labels.last() {
                Some(labels) => {
                    let target = labels.continue_target.clone();
                    self.fn_ctx.emit_br(&target);
                }
                None => self.unsupported("循环外的 `continue`"),
            },
            MirStatement::Expression { expression } => {
                let _ = self.emit_expression(*expression);
            }
            MirStatement::Return { value } => {
                let val = match value {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                let ret_val = if !self.finally_stack.is_empty() {
                    let slot = self.fn_ctx.alloc_slot();
                    self.fn_ctx
                        .push_inst(&format!("store i64 {val}, ptr {slot}"));
                    let saved_finally = std::mem::take(&mut self.finally_stack);
                    for fin_stmts in saved_finally.iter().rev() {
                        if self.fn_ctx.terminated {
                            break;
                        }
                        self.emit_statements(fin_stmts);
                    }
                    self.finally_stack = saved_finally;
                    self.load_i64(&slot)
                } else {
                    val
                };
                if !self.fn_ctx.terminated {
                    if self.in_async_fn {
                        let wrapped = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{wrapped} = call i64 @tsp_promise_resolve(i64 {ret_val})"
                        ));
                        self.fn_ctx.emit_ret(&wrapped);
                    } else {
                        self.fn_ctx.emit_ret(&ret_val);
                    }
                }
            }
            MirStatement::MatchYield { value } => {
                let val = self.emit_expression(*value);
                if let Some(ctx) = self.match_contexts.last().cloned() {
                    self.fn_ctx
                        .push_inst(&format!("store i64 {val}, ptr {}", ctx.result_slot));
                    self.fn_ctx.emit_br(&ctx.end_label);
                } else {
                    self.unsupported("`match` 外的 `yield`");
                }
            }
            MirStatement::Try {
                body,
                catches,
                finally_body,
            } => {
                self.emit_try_statement(body, catches, finally_body.as_deref());
            }
            MirStatement::GenLabel(id) => {
                let label = format!("gen_bb_{id}");
                self.fn_ctx.emit_label(&label);
            }
            MirStatement::GenGoto(id) => {
                let label = format!("gen_bb_{id}");
                self.fn_ctx.emit_br(&label);
            }
            MirStatement::GenBranch {
                condition,
                when_true,
                when_false,
            } => {
                let cond_word = self.emit_expression(*condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let t = format!("gen_bb_{when_true}");
                let f = format!("gen_bb_{when_false}");
                self.fn_ctx.emit_cond_br(&cond_i1, &t, &f);
            }
            MirStatement::GenYield { value, resume } => {
                let val = self.emit_expression(*value);
                let resume_word = resume.to_string();
                self.store_var("$gen_state", &resume_word);
                let res = self.emit_tagged_enum_words(0, &[val]);
                let finished = if self.in_async_fn {
                    let wrapped = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{wrapped} = call i64 @tsp_promise_resolve(i64 {res})"
                    ));
                    wrapped
                } else {
                    res
                };
                self.fn_ctx.emit_ret(&finished);
            }
            MirStatement::GenReturn { value } => {
                let val = match value {
                    Some(expr) => self.emit_expression(*expr),
                    None => "0".to_owned(),
                };
                self.store_var("$gen_state", "-1");
                self.store_var("$gen_ret", &val);
                let res = self.emit_tagged_enum_words(1, &[val]);
                // Clear the stored return value after the first completion so
                // subsequent `.next()` calls yield Done(undefined).
                self.store_var("$gen_ret", "0");
                let finished = if self.in_async_fn {
                    let wrapped = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{wrapped} = call i64 @tsp_promise_resolve(i64 {res})"
                    ));
                    wrapped
                } else {
                    res
                };
                self.fn_ctx.emit_ret(&finished);
            }
        }
    }

    fn emit_expression(&mut self, id: mir::MirExprId) -> String {
        let expression = self.module.expression(id).clone();
        match expression {
            MirExpression::Missing => "0".to_owned(),
            MirExpression::Literal(literal) => self.emit_literal(&literal),
            MirExpression::Local { name } => self.load_var_or_fn(&name),
            MirExpression::Binary { op, left, right } => {
                let left_val = self.emit_expression(left);
                let right_val = self.emit_expression(right);
                let left_kind = self.expression_value_kind(left);
                let right_kind = self.expression_value_kind(right);
                if matches!(op.as_str(), "==" | "===" | "!=" | "!==")
                    && ((self.is_optional_string_code_point(left)
                        && right_kind == MirValueKind::Undefined)
                        || (self.is_optional_string_code_point(right)
                            && left_kind == MirValueKind::Undefined))
                {
                    let value = if self.is_optional_string_code_point(left) {
                        left_val
                    } else {
                        right_val
                    };
                    return self.emit_optional_undefined_compare(&value, &op);
                }
                if op == "+" && self.binary_add_is_string(left, right) {
                    let left_str = self.emit_value_to_string(&left_val, left_kind);
                    let right_str = self.emit_value_to_string(&right_val, right_kind);
                    self.emit_string_concat(&left_str, &right_str)
                } else if matches!(
                    op.as_str(),
                    "==" | "===" | "!=" | "!==" | "<" | "<=" | ">" | ">="
                ) && self.expression_value_kind(left) == MirValueKind::String
                    && self.expression_value_kind(right) == MirValueKind::String
                {
                    self.emit_string_compare(&op, &left_val, &right_val)
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    let left_is_float = left_kind == MirValueKind::Float;
                    let right_is_float = right_kind == MirValueKind::Float;
                    self.emit_float_binary(
                        &op,
                        &left_val,
                        left_is_float,
                        &right_val,
                        right_is_float,
                    )
                } else {
                    self.emit_int_binary(&op, &left_val, &right_val)
                }
            }
            MirExpression::ShortCircuit { op, left, right } => {
                self.emit_short_circuit(&op, left, right)
            }
            MirExpression::Unary { op, operand } => {
                let val = self.emit_expression(operand);
                if self.expression_value_kind(operand) == MirValueKind::Float {
                    match op.as_str() {
                        "-" => {
                            let f = self.bitcast_i64_to_double(&val);
                            let neg = self.fn_ctx.fresh_reg();
                            self.fn_ctx.push_inst(&format!("{neg} = fneg double {f}"));
                            self.bitcast_double_to_i64(&neg)
                        }
                        "+" => val,
                        "!" => {
                            let f = self.bitcast_i64_to_double(&val);
                            let cmp = self.fn_ctx.fresh_reg();
                            self.fn_ctx
                                .push_inst(&format!("{cmp} = fcmp oeq double {f}, 0.0"));
                            self.zext_i1_to_i64(&cmp)
                        }
                        _ => self.emit_int_unary(&op, &val),
                    }
                } else {
                    self.emit_int_unary(&op, &val)
                }
            }
            MirExpression::Update {
                op,
                prefix,
                operand,
            } => {
                let name = match self.module.expression(operand) {
                    MirExpression::Local { name } => name.clone(),
                    _ => {
                        self.unsupported("自增/自减的非局部变量操作数");
                        return "0".to_owned();
                    }
                };
                let old = self.load_var(&name);
                let updated = self.fn_ctx.fresh_reg();
                let helper = if op == "++" {
                    "@tsp_int_add_checked"
                } else {
                    "@tsp_int_sub_checked"
                };
                self.fn_ctx
                    .push_inst(&format!("{updated} = call i64 {helper}(i64 {old}, i64 1)"));
                self.store_var(&name, &updated);
                if prefix {
                    updated
                } else {
                    old
                }
            }
            MirExpression::UpdateIndex {
                object,
                index,
                op,
                prefix,
                kind,
            } => {
                let obj_word = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_word);
                let old = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{old} = call i64 @tsp_array_index(ptr {obj_ptr}, i64 {idx_val})"
                ));
                let one = "1".to_owned();
                let delta = if kind == MirValueKind::Float {
                    let one_f = (1.0f64).to_bits() as i64;
                    let _ = one_f;
                    let old_f = self.bitcast_i64_to_double(&old);
                    let one_d = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{one_d} = fadd double 1.0, 0.0"));
                    let updated_f = self.fn_ctx.fresh_reg();
                    let inst = if op == "++" { "fadd" } else { "fsub" };
                    self.fn_ctx
                        .push_inst(&format!("{updated_f} = {inst} double {old_f}, 1.0"));
                    self.bitcast_double_to_i64(&updated_f)
                } else {
                    let updated = self.fn_ctx.fresh_reg();
                    let helper = if op == "++" {
                        "@tsp_int_add_checked"
                    } else {
                        "@tsp_int_sub_checked"
                    };
                    self.fn_ctx.push_inst(&format!(
                        "{updated} = call i64 {helper}(i64 {old}, i64 {one})"
                    ));
                    updated
                };
                self.emit_array_set(&obj_word, &idx_val, &delta);
                if prefix {
                    delta
                } else {
                    old
                }
            }
            MirExpression::UpdateField {
                object,
                offset,
                op,
                prefix,
            } => {
                let obj_word = self.emit_expression(object);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                let old = self.load_i64(&slot_ptr);
                let updated = self.fn_ctx.fresh_reg();
                let helper = if op == "++" {
                    "@tsp_int_add_checked"
                } else {
                    "@tsp_int_sub_checked"
                };
                self.fn_ctx
                    .push_inst(&format!("{updated} = call i64 {helper}(i64 {old}, i64 1)"));
                self.fn_ctx
                    .push_inst(&format!("store i64 {updated}, ptr {slot_ptr}"));
                if prefix {
                    updated
                } else {
                    old
                }
            }
            MirExpression::TaggedEnumSpread { tag, segments } => {
                let arr_word = self.emit_array_concat(&segments);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_tagged_from_array(i64 {tag}, i64 {arr_word})"
                ));
                res
            }
            MirExpression::AsCast {
                value,
                target_class_id,
                target_kind,
                known_kind,
            } => {
                let val = self.emit_expression(value);
                if let Some(cid) = target_class_id {
                    let ok = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{ok} = call i64 @tsp_instanceof(i64 {val}, i64 {cid})"
                    ));
                    let ok_i1 = self.is_nonzero(&ok);
                    let pass = self.fn_ctx.fresh_label("cast_ok");
                    let fail = self.fn_ctx.fresh_label("cast_fail");
                    self.fn_ctx.emit_cond_br(&ok_i1, &pass, &fail);
                    self.fn_ctx.emit_label(&fail);
                    self.fn_ctx
                        .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                    self.fn_ctx.push_inst("unreachable");
                    self.fn_ctx.terminated = true;
                    self.fn_ctx.emit_label(&pass);
                    let pass = self.fn_ctx.fresh_label("cast_done");
                    self.fn_ctx.emit_label(&pass);
                    val
                } else if let Some(target) = target_kind {
                    let compatible = match target {
                        MirValueKind::Int => matches!(
                            known_kind,
                            MirValueKind::Int | MirValueKind::Float | MirValueKind::Unknown
                        ),
                        MirValueKind::String => {
                            matches!(known_kind, MirValueKind::String | MirValueKind::Unknown)
                        }
                        MirValueKind::Boolean => {
                            matches!(known_kind, MirValueKind::Boolean | MirValueKind::Unknown)
                        }
                        MirValueKind::Null | MirValueKind::Undefined => {
                            matches!(known_kind, MirValueKind::Unknown)
                                || known_kind == target
                                || known_kind == MirValueKind::Null
                                || known_kind == MirValueKind::Undefined
                        }
                        _ => true,
                    };
                    if !compatible {
                        self.fn_ctx
                            .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                        self.fn_ctx.push_inst("unreachable");
                        self.fn_ctx.terminated = true;
                    }
                    val
                } else {
                    val
                }
            }
            MirExpression::AsCastDesc { value, target } => {
                let val = self.emit_expression(value);
                let desc_word = self.emit_expression(target);
                let desc_ptr = self.inttoptr(&desc_word);
                let val_kind = mir_kind_code(self.expression_value_kind(value));
                let ok = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ok} = call i64 @tsp_instanceof_desc(i64 {val}, i64 {val_kind}, ptr {desc_ptr})"
                ));
                let ok_i1 = self.is_nonzero(&ok);
                let pass = self.fn_ctx.fresh_label("cast_desc_ok");
                let fail = self.fn_ctx.fresh_label("cast_desc_fail");
                self.fn_ctx.emit_cond_br(&ok_i1, &pass, &fail);
                self.fn_ctx.emit_label(&fail);
                self.fn_ctx
                    .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                self.fn_ctx.push_inst("unreachable");
                self.fn_ctx.terminated = true;
                self.fn_ctx.emit_label(&pass);
                val
            }
            MirExpression::TypeDesc(index) => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = ptrtoint ptr @.tsp_td_{index} to i64"));
                res
            }
            MirExpression::TypeDescBuild { kind, id, args } => {
                let (count, argv) = self.emit_desc_args_ptr(&args);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_make_type_desc(i64 {kind}, i64 {id}, i64 {count}, ptr {argv})"
                ));
                self.ptrtoint(&ptr)
            }
            MirExpression::ClassTypeArg { object, index } => {
                let obj_word = self.emit_expression(object);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_get_type_arg(i64 {obj_word}, i64 {index})"
                ));
                res
            }
            MirExpression::GenericCall {
                callee,
                args,
                type_args,
            } => {
                let name = match self.module.expression(callee) {
                    MirExpression::Local { name } => name.clone(),
                    _ => {
                        self.unsupported("泛型调用的非直接目标");
                        return "0".to_owned();
                    }
                };
                let mut extra = Vec::with_capacity(type_args.len());
                for ta in &type_args {
                    let word = self.emit_expression(*ta);
                    let desc_ptr = self.inttoptr(&word);
                    let direct = self.ptrtoint_of_desc(&desc_ptr);
                    extra.push(direct);
                }
                self.emit_direct_call_with_extra(&name, &args, extra)
            }
            MirExpression::InstanceOfDesc { value, target } => {
                let val = self.emit_expression(value);
                let desc_word = self.emit_expression(target);
                let desc_ptr = self.inttoptr(&desc_word);
                let val_kind = mir_kind_code(self.expression_value_kind(value));
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_instanceof_desc(i64 {val}, i64 {val_kind}, ptr {desc_ptr})"
                ));
                res
            }
            MirExpression::PromiseCombinator {
                kind,
                values,
                iterable_plan,
            } => {
                let values_kind = self.expression_value_kind(values);
                let arr_word = if values_kind == MirValueKind::String {
                    let string_word = self.emit_expression(values);
                    let string_ptr = self.inttoptr(&string_word);
                    let array_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{array_ptr} = call ptr @tsp_string_to_array(ptr {string_ptr})"
                    ));
                    self.ptrtoint(&array_ptr)
                } else if let Some(plan) = iterable_plan {
                    self.emit_iterable_to_array(values, plan)
                } else {
                    self.emit_expression(values)
                };
                let helper = match kind {
                    mir::MirPromiseCombinator::All => "@tsp_promise_all",
                    mir::MirPromiseCombinator::Race => "@tsp_promise_race",
                    mir::MirPromiseCombinator::AllSettled => "@tsp_promise_all_settled",
                    mir::MirPromiseCombinator::Any => "@tsp_promise_any",
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 {helper}(i64 {arr_word})"));
                res
            }
            MirExpression::PromiseWithResolvers => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_with_resolvers()"));
                res
            }
            MirExpression::SetTimeout {
                callback,
                delay,
                args,
            } => {
                let cb = self.emit_expression(callback);
                let delay_word = match delay {
                    Some(d) => self.emit_expression(d),
                    None => "0".to_owned(),
                };
                let args_word = self.emit_array_literal(&args);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_set_timeout(i64 {cb}, i64 {delay_word}, i64 {args_word})"
                ));
                res
            }
            MirExpression::ClearTimeout { handle } => {
                let handle_word = match handle {
                    Some(h) => self.emit_expression(h),
                    None => "0".to_owned(),
                };
                self.fn_ctx
                    .push_inst(&format!("call void @tsp_clear_timeout(i64 {handle_word})"));
                "0".to_owned()
            }
            MirExpression::AbortControllerNew => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_abort_controller_new()"));
                res
            }
            MirExpression::AbortSignalAbort { reason } => {
                let reason_word = match reason {
                    Some(r) => self.emit_expression(r),
                    None => "0".to_owned(),
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_abort_signal_abort(i64 {reason_word})"
                ));
                res
            }
            MirExpression::Assign { target, op, value } => {
                self.emit_assign_expression(&target, op.as_deref(), value)
            }
            MirExpression::Call { callee, args } => self.emit_call(callee, &args),
            MirExpression::SpreadCall { callee, args } => self.emit_spread_call(callee, &args),
            MirExpression::Member { object, property } => {
                let obj_val = self.emit_expression(object);
                self.emit_member(&property, object, &obj_val)
            }
            MirExpression::Index { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                self.emit_index(object, &obj_val, &idx_val)
            }
            MirExpression::StringCodePointAt { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_val);
                let result = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{result} = call ptr @tsp_string_code_point_string_at(ptr {obj_ptr}, i64 {idx_val})"
                ));
                self.ptrtoint(&result)
            }
            MirExpression::StringCodePointStep { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_val);
                self.emit_std_i64(
                    "@tsp_string_code_point_step",
                    &[format!("ptr {obj_ptr}"), format!("i64 {idx_val}")],
                )
            }
            MirExpression::OptionalMember { object, property } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let obj_val = self.emit_expression(object);
                let is_nz = self.is_nonzero(&obj_val);
                let some_lbl = self.fn_ctx.fresh_label("opt_member_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_member_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let res = self.emit_member(&property, object, &obj_val);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::OptionalIndex { object, index } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let obj_val = self.emit_expression(object);
                let is_nz = self.is_nonzero(&obj_val);
                let some_lbl = self.fn_ctx.fresh_label("opt_index_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_index_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let idx_val = self.emit_expression(index);
                let res = self.emit_index(object, &obj_val, &idx_val);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::OptionalCall { callee, args } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let clos_word = self.emit_expression(callee);
                let is_nz = self.is_nonzero(&clos_word);
                let some_lbl = self.fn_ctx.fresh_label("opt_call_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_call_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let res = self.emit_closure_call_with_args(&clos_word, &args, None);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let cond_word = self.emit_expression(condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let then_lbl = self.fn_ctx.fresh_label("cond_then");
                let else_lbl = self.fn_ctx.fresh_label("cond_else");
                let end_lbl = self.fn_ctx.fresh_label("cond_end");
                self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &else_lbl);
                self.fn_ctx.emit_label(&then_lbl);
                let true_val = self.emit_expression(when_true);
                self.fn_ctx
                    .push_inst(&format!("store i64 {true_val}, ptr {result_slot}"));
                self.fn_ctx.emit_br(&end_lbl);
                self.fn_ctx.emit_label(&else_lbl);
                let false_val = self.emit_expression(when_false);
                self.fn_ctx
                    .push_inst(&format!("store i64 {false_val}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::ArrayLiteral { elements, .. } => self.emit_array_literal(&elements),
            MirExpression::ArrayConcat { elements } => self.emit_array_concat(&elements),
            MirExpression::TaggedEnum { tag, fields } => self.emit_tagged_enum(tag, &fields),
            MirExpression::HeapLoad { object, offset } => {
                let obj_word = self.emit_expression(object);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                self.load_i64(&slot_ptr)
            }
            MirExpression::MakeClosure { function, captures } => {
                self.emit_make_closure(&function, &captures)
            }
            MirExpression::SpecialTest { kind, operand } => {
                let val = self.emit_expression(operand);
                let helper = match kind {
                    MirSpecialTest::IsNaN => "@tsp_is_nan",
                    MirSpecialTest::IsInfinity | MirSpecialTest::IsPositiveInfinity => {
                        "@tsp_is_pos_inf"
                    }
                    MirSpecialTest::IsNegativeInfinity => "@tsp_is_neg_inf",
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 {helper}(i64 {val})"));
                res
            }
            MirExpression::HeapStore {
                object,
                offset,
                value,
            } => {
                let obj_word = self.emit_expression(object);
                let val = self.emit_expression(value);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                self.fn_ctx
                    .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
                val
            }
            MirExpression::NewObject {
                class_id,
                class_name,
                field_count,
                ctor_fn,
                args,
                type_descs,
            } => self.emit_new_object(
                class_id,
                &class_name,
                field_count,
                &ctor_fn,
                &args,
                &type_descs,
            ),
            MirExpression::VirtualCall {
                object,
                vtable_slot,
                args,
            } => self.emit_virtual_call(object, vtable_slot, &args),
            MirExpression::InstanceOf {
                value,
                target_class_id,
            } => {
                if mir_kind_code(self.expression_value_kind(value)) != 0 {
                    "0".to_owned()
                } else {
                    let val = self.emit_expression(value);
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_instanceof(i64 {val}, i64 {target_class_id})"
                    ));
                    res
                }
            }
            MirExpression::TemplateConcat { quasis, parts } => {
                self.emit_template_concat(&quasis, &parts)
            }
            MirExpression::Match {
                subject,
                subject_name,
                arms,
            } => self.emit_match(subject, &subject_name, &arms),
            MirExpression::Await { operand } => {
                let raw = self.emit_expression(operand);
                let unwrapped = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{unwrapped} = call i64 @tsp_await_unwrap(i64 {raw})"
                ));
                let flag = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{flag} = load i64, ptr @.tsp_rejected_flag"));
                let is_rej = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_rej} = icmp ne i64 {flag}, 0"));
                if let Some(target) = self.reject_targets.last().cloned() {
                    let cont = self.fn_ctx.fresh_label("await_ok");
                    self.fn_ctx.emit_cond_br(&is_rej, &target, &cont);
                    self.fn_ctx.emit_label(&cont);
                }
                unwrapped
            }
            MirExpression::PromiseResolve { value } => {
                let v = self.emit_expression(value);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_resolve(i64 {v})"));
                res
            }
            MirExpression::PromiseReject { reason } => {
                let r = self.emit_expression(reason);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_reject(i64 {r})"));
                res
            }
            MirExpression::PromiseNew { executor } => {
                let ex = self.emit_expression(executor);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_new(i64 {ex})"));
                res
            }
        }
    }

    /// Evaluates descriptor argument expressions into a contiguous argument
    /// buffer, returning `(count, ptr)`.
    fn emit_desc_args_ptr(&mut self, args: &[mir::MirExprId]) -> (usize, String) {
        if args.is_empty() {
            return (0, "null".to_owned());
        }
        let arr_word = self.emit_array_literal(args);
        let arr_ptr = self.inttoptr(&arr_word);
        let argv = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
        ));
        (args.len(), argv)
    }

    fn ptrtoint_of_desc(&mut self, desc_ptr: &str) -> String {
        self.ptrtoint(desc_ptr)
    }

    fn emit_try_statement(
        &mut self,
        body: &[MirStatement],
        catches: &[mir::MirCatchClause],
        finally_body: Option<&[MirStatement]>,
    ) {
        let end_lbl = self.fn_ctx.fresh_label("try_end");
        let finally_lbl = finally_body.map(|_| self.fn_ctx.fresh_label("try_finally"));
        let post_try_lbl = finally_lbl.clone().unwrap_or_else(|| end_lbl.clone());
        let catch_dispatch_lbl =
            (!catches.is_empty()).then(|| self.fn_ctx.fresh_label("catch_dispatch"));

        if let Some(fin) = finally_body {
            self.finally_stack.push(fin.to_vec());
        }

        let pushed_try_reject = if let Some(ref c_lbl) = catch_dispatch_lbl {
            self.reject_targets.push(c_lbl.clone());
            true
        } else if let Some(ref f_lbl) = finally_lbl {
            self.reject_targets.push(f_lbl.clone());
            true
        } else {
            false
        };

        self.emit_statements(body);
        if pushed_try_reject {
            self.reject_targets.pop();
        }
        self.fn_ctx.emit_br(&post_try_lbl);

        if let Some(c_lbl) = catch_dispatch_lbl {
            self.fn_ctx.emit_label(&c_lbl);
            let err_val = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{err_val} = load i64, ptr @.tsp_rejected_val"));

            let pushed_catch_reject = if let Some(ref f_lbl) = finally_lbl {
                self.reject_targets.push(f_lbl.clone());
                true
            } else {
                false
            };

            for clause in catches {
                let clause_body_lbl = self.fn_ctx.fresh_label("catch_body");
                let next_clause_lbl = self.fn_ctx.fresh_label("catch_next");

                if !clause.test_class_ids.is_empty() {
                    let mut matched_any: Option<String> = None;
                    for &cid in &clause.test_class_ids {
                        let inst = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{inst} = call i64 @tsp_instanceof(i64 {err_val}, i64 {cid})"
                        ));
                        let cond = self.is_nonzero(&inst);
                        matched_any = Some(match matched_any {
                            None => cond,
                            Some(prev) => {
                                let merged = self.fn_ctx.fresh_reg();
                                self.fn_ctx
                                    .push_inst(&format!("{merged} = or i1 {prev}, {cond}"));
                                merged
                            }
                        });
                    }
                    if let Some(cond) = matched_any {
                        let pass_lbl = self.fn_ctx.fresh_label("catch_type_ok");
                        self.fn_ctx.emit_cond_br(&cond, &pass_lbl, &next_clause_lbl);
                        self.fn_ctx.emit_label(&pass_lbl);
                    }
                }

                if let Some(ref binding) = clause.binding {
                    self.fn_ctx.ensure_local(binding);
                    self.store_var(binding, &err_val);
                }

                if let Some(guard) = clause.guard {
                    let guard_word = self.emit_expression(guard);
                    let guard_i1 = self.is_nonzero(&guard_word);
                    self.fn_ctx
                        .emit_cond_br(&guard_i1, &clause_body_lbl, &next_clause_lbl);
                } else {
                    self.fn_ctx.emit_br(&clause_body_lbl);
                }

                self.fn_ctx.emit_label(&clause_body_lbl);
                self.fn_ctx
                    .push_inst("store i64 0, ptr @.tsp_rejected_flag");
                self.emit_statements(&clause.body);
                self.fn_ctx.emit_br(&post_try_lbl);
                self.fn_ctx.emit_label(&next_clause_lbl);
            }

            if pushed_catch_reject {
                self.reject_targets.pop();
            }

            // No catch clause matched: propagate rejection to finally or outer handler.
            if let Some(ref f_lbl) = finally_lbl {
                self.fn_ctx.emit_br(f_lbl);
            } else if let Some(outer) = self.reject_targets.last().cloned() {
                self.fn_ctx.emit_br(&outer);
            } else {
                self.fn_ctx.emit_br(&end_lbl);
            }
        }

        if finally_body.is_some() {
            self.finally_stack.pop();
        }

        if let (Some(f_lbl), Some(fin_stmts)) = (finally_lbl, finally_body) {
            self.fn_ctx.emit_label(&f_lbl);
            let saved_flag_slot = self.fn_ctx.alloc_slot();
            let saved_val_slot = self.fn_ctx.alloc_slot();
            let cur_flag = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cur_flag} = load i64, ptr @.tsp_rejected_flag"));
            self.fn_ctx
                .push_inst(&format!("store i64 {cur_flag}, ptr {saved_flag_slot}"));
            let cur_val = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cur_val} = load i64, ptr @.tsp_rejected_val"));
            self.fn_ctx
                .push_inst(&format!("store i64 {cur_val}, ptr {saved_val_slot}"));
            self.fn_ctx
                .push_inst("store i64 0, ptr @.tsp_rejected_flag");

            self.emit_statements(fin_stmts);

            if !self.fn_ctx.terminated {
                let was_rej = self.load_i64(&saved_flag_slot);
                let had_rej = self.is_nonzero(&was_rej);
                let reprop_lbl = self.fn_ctx.fresh_label("finally_reprop");
                self.fn_ctx.emit_cond_br(&had_rej, &reprop_lbl, &end_lbl);
                self.fn_ctx.emit_label(&reprop_lbl);
                let saved_err = self.load_i64(&saved_val_slot);
                self.fn_ctx
                    .push_inst("store i64 1, ptr @.tsp_rejected_flag");
                self.fn_ctx
                    .push_inst(&format!("store i64 {saved_err}, ptr @.tsp_rejected_val"));
                if let Some(outer) = self.reject_targets.last().cloned() {
                    self.fn_ctx.emit_br(&outer);
                } else {
                    self.fn_ctx.emit_br(&end_lbl);
                }
            }
        }

        self.fn_ctx.emit_label(&end_lbl);
    }

    fn emit_literal(&mut self, literal: &MirLiteral) -> String {
        match literal {
            MirLiteral::Int(value) => value.to_string(),
            MirLiteral::Float(value) => (value.to_bits() as i64).to_string(),
            MirLiteral::Boolean(value) => if *value { "1" } else { "0" }.to_owned(),
            MirLiteral::String(value) => {
                let sym = self.strings.intern(value);
                self.ptrtoint(&sym)
            }
            MirLiteral::Null | MirLiteral::Undefined => "0".to_owned(),
        }
    }

    fn emit_assign_expression(
        &mut self,
        target: &str,
        op: Option<&str>,
        value: mir::MirExprId,
    ) -> String {
        if target.is_empty() {
            if let MirExpression::ArrayLiteral {
                elements,
                element_kinds,
            } = self.module.expression(value).clone()
            {
                if elements.len() == 3 && elements.len() == element_kinds.len() {
                    let arr_word = self.emit_expression(elements[0]);
                    let idx_val = self.emit_expression(elements[1]);
                    let val = self.emit_expression(elements[2]);
                    self.emit_array_set(&arr_word, &idx_val, &val);
                    return val;
                }
            }
            self.unsupported("下标赋值表达式");
            return "0".to_owned();
        }

        match op {
            Some("&&") | Some("||") | Some("??") => {
                let result_slot = self.fn_ctx.alloc_slot();
                let current = self.load_var(target);
                let is_nz = self.is_nonzero(&current);
                let eval_rhs = self.fn_ctx.fresh_label("compound_logic_rhs");
                let skip_rhs = self.fn_ctx.fresh_label("compound_logic_skip");
                let end = self.fn_ctx.fresh_label("compound_logic_end");
                if matches!(op, Some("||") | Some("??")) {
                    self.fn_ctx.emit_cond_br(&is_nz, &skip_rhs, &eval_rhs);
                } else {
                    self.fn_ctx.emit_cond_br(&is_nz, &eval_rhs, &skip_rhs);
                }

                self.fn_ctx.emit_label(&eval_rhs);
                let rhs = self.emit_expression(value);
                self.store_var(target, &rhs);
                self.fn_ctx
                    .push_inst(&format!("store i64 {rhs}, ptr {result_slot}"));
                self.fn_ctx.emit_br(&end);

                self.fn_ctx.emit_label(&skip_rhs);
                let kept = self.load_var(target);
                self.fn_ctx
                    .push_inst(&format!("store i64 {kept}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end);
                self.load_i64(&result_slot)
            }
            Some(op) => {
                let current = self.load_var(target);
                let rhs = self.emit_expression(value);
                let target_kind = self
                    .module
                    .value_kinds
                    .get(target)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown);
                let value_kind = self.expression_value_kind(value);
                if op == "+"
                    && (target_kind == MirValueKind::String || value_kind == MirValueKind::String)
                {
                    let left_str = self.emit_value_to_string(&current, target_kind);
                    let right_str = self.emit_value_to_string(&rhs, value_kind);
                    let updated = self.emit_string_concat(&left_str, &right_str);
                    self.store_var(target, &updated);
                    return updated;
                }
                let target_is_float = target_kind == MirValueKind::Float;
                let value_is_float = value_kind == MirValueKind::Float;
                let updated = if target_is_float || value_is_float {
                    self.emit_float_binary(op, &current, target_is_float, &rhs, value_is_float)
                } else {
                    self.emit_int_binary(op, &current, &rhs)
                };
                self.store_var(target, &updated);
                updated
            }
            None => {
                let rhs = self.emit_expression(value);
                self.store_var(target, &rhs);
                rhs
            }
        }
    }

    fn emit_float_binary(
        &mut self,
        op: &str,
        left: &str,
        left_is_float: bool,
        right: &str,
        right_is_float: bool,
    ) -> String {
        let lhs = if left_is_float {
            self.bitcast_i64_to_double(left)
        } else {
            self.sitofp_i64_to_double(left)
        };
        let rhs = if right_is_float {
            self.bitcast_i64_to_double(right)
        } else {
            self.sitofp_i64_to_double(right)
        };
        match op {
            "+" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fadd double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "-" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fsub double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "*" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fmul double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "/" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fdiv double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "%" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call double @fmod(double {lhs}, double {rhs})"
                ));
                self.bitcast_double_to_i64(&res)
            }
            "**" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call double @pow(double {lhs}, double {rhs})"
                ));
                self.bitcast_double_to_i64(&res)
            }
            "==" | "===" => self.emit_fcmp("oeq", &lhs, &rhs),
            "!=" | "!==" => self.emit_fcmp("une", &lhs, &rhs),
            "<" => self.emit_fcmp("olt", &lhs, &rhs),
            "<=" => self.emit_fcmp("ole", &lhs, &rhs),
            ">" => self.emit_fcmp("ogt", &lhs, &rhs),
            ">=" => self.emit_fcmp("oge", &lhs, &rhs),
            other => {
                self.unsupported(format!("浮点二元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    fn emit_fcmp(&mut self, pred: &str, lhs: &str, rhs: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = fcmp {pred} double {lhs}, {rhs}"));
        self.zext_i1_to_i64(&cmp)
    }

    fn emit_int_binary(&mut self, op: &str, left: &str, right: &str) -> String {
        match op {
            "+" => self.emit_checked_int_call("@tsp_int_add_checked", left, right),
            "-" => self.emit_checked_int_call("@tsp_int_sub_checked", left, right),
            "*" => self.emit_checked_int_call("@tsp_int_mul_checked", left, right),
            "/" | "%" => {
                let helper = if op == "/" {
                    "@tsp_int_div_checked"
                } else {
                    "@tsp_int_rem_checked"
                };
                self.emit_checked_int_call(helper, left, right)
            }
            "&" => self.emit_simple_binop("and", left, right),
            "|" => self.emit_simple_binop("or", left, right),
            "^" => self.emit_simple_binop("xor", left, right),
            "<<" | ">>" | ">>>" => {
                let masked = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{masked} = and i64 {right}, 63"));
                let mnemonic = match op {
                    "<<" => "shl",
                    ">>" => "ashr",
                    ">>>" => "lshr",
                    _ => unreachable!(),
                };
                self.emit_simple_binop(mnemonic, left, &masked)
            }
            "**" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_int_pow_checked(i64 {left}, i64 {right})"
                ));
                res
            }
            "==" | "===" => self.emit_icmp("eq", left, right),
            "!=" | "!==" => self.emit_icmp("ne", left, right),
            "<" => self.emit_icmp("slt", left, right),
            "<=" => self.emit_icmp("sle", left, right),
            ">" => self.emit_icmp("sgt", left, right),
            ">=" => self.emit_icmp("sge", left, right),
            other => {
                self.unsupported(format!("二元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    fn emit_checked_int_call(&mut self, helper: &str, left: &str, right: &str) -> String {
        let result = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{result} = call i64 {helper}(i64 {left}, i64 {right})"
        ));
        result
    }

    fn emit_simple_binop(&mut self, inst: &str, left: &str, right: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = {inst} i64 {left}, {right}"));
        res
    }

    fn emit_icmp(&mut self, pred: &str, left: &str, right: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = icmp {pred} i64 {left}, {right}"));
        self.zext_i1_to_i64(&cmp)
    }

    fn emit_string_compare(&mut self, op: &str, left: &str, right: &str) -> String {
        let left_ptr = self.inttoptr(left);
        let right_ptr = self.inttoptr(right);
        let cmp_i32 = self.fn_ctx.fresh_reg();
        let helper = if matches!(op, "==" | "===" | "!=" | "!==") {
            "@strcmp"
        } else {
            "@tsp_string_compare_utf16"
        };
        self.fn_ctx.push_inst(&format!(
            "{cmp_i32} = call i32 {helper}(ptr {left_ptr}, ptr {right_ptr})"
        ));
        let pred = match op {
            "==" | "===" => "eq",
            "!=" | "!==" => "ne",
            "<" => "slt",
            "<=" => "sle",
            ">" => "sgt",
            ">=" => "sge",
            _ => unreachable!(),
        };
        let cmp_i1 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp_i1} = icmp {pred} i32 {cmp_i32}, 0"));
        self.zext_i1_to_i64(&cmp_i1)
    }

    fn emit_int_unary(&mut self, op: &str, val: &str) -> String {
        match op {
            "-" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_int_neg_checked(i64 {val})"));
                res
            }
            "+" => val.to_owned(),
            "!" => {
                let cmp = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{cmp} = icmp eq i64 {val}, 0"));
                self.zext_i1_to_i64(&cmp)
            }
            "~" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!("{res} = xor i64 {val}, -1"));
                res
            }
            other => {
                self.unsupported(format!("一元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    fn emit_short_circuit(
        &mut self,
        op: &str,
        left: mir::MirExprId,
        right: mir::MirExprId,
    ) -> String {
        let result_slot = self.fn_ctx.alloc_slot();
        let left_val = self.emit_expression(left);
        self.fn_ctx
            .push_inst(&format!("store i64 {left_val}, ptr {result_slot}"));
        let is_nz = self.is_nonzero(&left_val);
        let eval_rhs = self.fn_ctx.fresh_label("sc_rhs");
        let end = self.fn_ctx.fresh_label("sc_end");
        if matches!(op, "||" | "??") {
            self.fn_ctx.emit_cond_br(&is_nz, &end, &eval_rhs);
        } else {
            self.fn_ctx.emit_cond_br(&is_nz, &eval_rhs, &end);
        }
        self.fn_ctx.emit_label(&eval_rhs);
        let right_val = self.emit_expression(right);
        self.fn_ctx
            .push_inst(&format!("store i64 {right_val}, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }

    fn emit_match(
        &mut self,
        subject: mir::MirExprId,
        subject_name: &str,
        arms: &[mir::MirMatchArm],
    ) -> String {
        let result_slot = self.fn_ctx.alloc_slot();
        let subject_val = self.emit_expression(subject);
        self.store_var(subject_name, &subject_val);

        let end = self.fn_ctx.fresh_label("match_end");
        self.match_contexts.push(MatchContext {
            result_slot: result_slot.clone(),
            end_label: end.clone(),
        });
        for arm in arms {
            let next_arm = self.fn_ctx.fresh_label("match_next");
            if let Some(test) = arm.test {
                let test_val = self.emit_expression(test);
                let test_i1 = self.is_nonzero(&test_val);
                let passed = self.fn_ctx.fresh_label("match_test_ok");
                self.fn_ctx.emit_cond_br(&test_i1, &passed, &next_arm);
                self.fn_ctx.emit_label(&passed);
            }
            for (name, val_expr) in &arm.bindings {
                let val = self.emit_expression(*val_expr);
                self.store_var(name, &val);
            }
            if let Some(guard) = arm.guard {
                let guard_val = self.emit_expression(guard);
                let guard_i1 = self.is_nonzero(&guard_val);
                let guard_ok = self.fn_ctx.fresh_label("match_guard_ok");
                self.fn_ctx.emit_cond_br(&guard_i1, &guard_ok, &next_arm);
                self.fn_ctx.emit_label(&guard_ok);
            }
            match &arm.body {
                MirMatchBody::Expr(expr) => {
                    let body_val = self.emit_expression(*expr);
                    self.fn_ctx
                        .push_inst(&format!("store i64 {body_val}, ptr {result_slot}"));
                    self.fn_ctx.emit_br(&end);
                }
                MirMatchBody::Block(stmts) => {
                    self.emit_statements(stmts);
                    if !self.fn_ctx.terminated {
                        self.fn_ctx
                            .push_inst(&format!("store i64 0, ptr {result_slot}"));
                        self.fn_ctx.emit_br(&end);
                    }
                }
            }
            self.fn_ctx.emit_label(&next_arm);
        }
        self.match_contexts.pop();
        self.fn_ctx
            .push_inst(&format!("store i64 0, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }

    fn emit_member(&mut self, property: &str, object: mir::MirExprId, obj_val: &str) -> String {
        if property == "length" {
            let helper = match self.expression_value_kind(object) {
                MirValueKind::String => "@tsp_strlen",
                MirValueKind::Array
                | MirValueKind::Unknown
                | MirValueKind::Null
                | MirValueKind::Undefined => "@tsp_array_length",
                _ => {
                    self.unsupported(format!("成员 `{property}` 的目标类型"));
                    return "0".to_owned();
                }
            };
            let obj_ptr = self.inttoptr(obj_val);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{res} = call i64 {helper}(ptr {obj_ptr})"));
            return res;
        }
        if property == "signal" {
            let obj_ptr = self.inttoptr(obj_val);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_controller_signal(i64 {obj_val})"
            ));
            let _ = obj_ptr;
            return res;
        }
        if property == "aborted" {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_signal_aborted(i64 {obj_val})"
            ));
            return res;
        }
        if property == "reason" {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_signal_reason(i64 {obj_val})"
            ));
            return res;
        }
        if matches!(property, "promise" | "resolve" | "reject") {
            let obj_ptr = self.inttoptr(obj_val);
            let offset = match property {
                "promise" => 0,
                "resolve" => 1,
                _ => 2,
            };
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            return self.load_i64(&slot);
        }
        self.unsupported(format!("成员 `{property}`（目前不支持该成员访问）"));
        "0".to_owned()
    }

    fn emit_index(&mut self, object: mir::MirExprId, obj_val: &str, idx_val: &str) -> String {
        let obj_ptr = self.inttoptr(obj_val);
        if self.expression_value_kind(object) == MirValueKind::String {
            let res_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res_ptr} = call ptr @tsp_string_index(ptr {obj_ptr}, i64 {idx_val})"
            ));
            self.ptrtoint(&res_ptr)
        } else {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_array_index(ptr {obj_ptr}, i64 {idx_val})"
            ));
            res
        }
    }

    fn emit_array_literal(&mut self, elements: &[mir::MirExprId]) -> String {
        let count = elements.len();
        let bytes = 8 + count * 8;
        let arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {count}, ptr {arr_ptr}"));
        for (index, element) in elements.iter().enumerate() {
            let elem_val = self.emit_expression(*element);
            let slot_ptr = self.fn_ctx.fresh_reg();
            let elem_index = index + 1;
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {arr_ptr}, i64 {elem_index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {elem_val}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&arr_ptr)
    }

    fn emit_word_array(&mut self, values: &[String]) -> String {
        let count = values.len();
        let bytes = 8 + count * 8;
        let arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {count}, ptr {arr_ptr}"));
        for (index, value) in values.iter().enumerate() {
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {arr_ptr}, i64 {}",
                index + 1
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {value}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&arr_ptr)
    }

    fn emit_array_concat(&mut self, segments: &[MirArraySegment]) -> String {
        let mut arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_array_empty()"));
        for seg in segments {
            match seg {
                MirArraySegment::Value(expr) => {
                    let val = self.emit_expression(*expr);
                    let next_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{next_ptr} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {val})"
                    ));
                    arr_ptr = next_ptr;
                }
                MirArraySegment::Spread(expr) => {
                    let src_word = self.emit_expression(*expr);
                    let src_ptr = self.inttoptr(&src_word);
                    let next_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{next_ptr} = call ptr @tsp_array_append_all(ptr {arr_ptr}, ptr {src_ptr})"
                    ));
                    arr_ptr = next_ptr;
                }
            }
        }
        self.ptrtoint(&arr_ptr)
    }

    fn emit_tagged_enum_words(&mut self, tag: i64, values: &[String]) -> String {
        let bytes = 8 + values.len() * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {tag}, ptr {obj_ptr}"));
        for (index, val) in values.iter().enumerate() {
            let slot_ptr = self.fn_ctx.fresh_reg();
            let offset = index + 1;
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&obj_ptr)
    }

    fn emit_tagged_enum(&mut self, tag: i64, fields: &[mir::MirExprId]) -> String {
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            values.push(self.emit_expression(*field));
        }
        self.emit_tagged_enum_words(tag, &values)
    }

    fn emit_new_object(
        &mut self,
        class_id: i64,
        class_name: &str,
        field_count: usize,
        ctor_fn: &str,
        args: &[MirCallArg],
        type_descs: &[mir::MirExprId],
    ) -> String {
        let bytes = (2 + field_count) * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx.push_inst(&format!(
            "call void @llvm.memset.p0.i64(ptr {obj_ptr}, i8 0, i64 {bytes}, i1 false)"
        ));
        self.fn_ctx
            .push_inst(&format!("store i64 {class_id}, ptr {obj_ptr}"));
        let vt_slot = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{vt_slot} = getelementptr inbounds i64, ptr {obj_ptr}, i64 1"
        ));
        let vt_sym = user_vtable_symbol(class_name);
        self.fn_ctx
            .push_inst(&format!("store ptr {vt_sym}, ptr {vt_slot}"));
        let obj_word = self.ptrtoint(&obj_ptr);
        if !type_descs.is_empty() {
            let (count, argv) = self.emit_desc_args_ptr(type_descs);
            let desc = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{desc} = call ptr @tsp_make_class_desc(i64 {class_id}, i64 {count}, ptr {argv})"
            ));
            self.fn_ctx.push_inst(&format!(
                "call void @tsp_set_type_desc(i64 {obj_word}, ptr {desc})"
            ));
        }
        let thunk_sym = user_thunk_symbol(ctor_fn);
        let _ = self.emit_thunk_call_with_receiver(&thunk_sym, &obj_word, args);
        obj_word
    }

    fn emit_virtual_call(
        &mut self,
        object: mir::MirExprId,
        vtable_slot: usize,
        args: &[MirCallArg],
    ) -> String {
        let obj_word = self.emit_expression(object);
        self.emit_virtual_call_with_word(&obj_word, vtable_slot, args)
    }

    fn emit_virtual_call_with_word(
        &mut self,
        obj_word: &str,
        vtable_slot: usize,
        args: &[MirCallArg],
    ) -> String {
        let obj_ptr = self.inttoptr(obj_word);
        let vt_field = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{vt_field} = getelementptr inbounds i64, ptr {obj_ptr}, i64 1"
        ));
        let vt_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{vt_ptr} = load ptr, ptr {vt_field}"));
        let fn_slot = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{fn_slot} = getelementptr inbounds ptr, ptr {vt_ptr}, i64 {vtable_slot}"
        ));
        let thunk_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{thunk_ptr} = load ptr, ptr {fn_slot}"));
        self.emit_thunk_call_with_receiver(&thunk_ptr, obj_word, args)
    }

    fn emit_iterable_to_array(
        &mut self,
        object: mir::MirExprId,
        plan: mir::MirIterablePlan,
    ) -> String {
        let object_word = self.emit_expression(object);
        let iterator_word = match plan.iterator_slot {
            Some(iterator_slot) => {
                self.emit_virtual_call_with_word(&object_word, iterator_slot, &[])
            }
            None => object_word,
        };

        let array_slot = self.fn_ctx.alloc_slot();
        let initial_array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{initial_array} = call ptr @tsp_array_empty()"));
        self.fn_ctx
            .push_inst(&format!("store ptr {initial_array}, ptr {array_slot}"));

        let loop_label = self.fn_ctx.fresh_label("iterable_loop");
        let body_label = self.fn_ctx.fresh_label("iterable_body");
        let done_label = self.fn_ctx.fresh_label("iterable_done");
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&loop_label);

        let next_word = self.emit_virtual_call_with_word(&iterator_word, plan.next_slot, &[]);
        let result_ptr = self.inttoptr(&next_word);
        let tag_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{tag_ptr} = getelementptr inbounds i64, ptr {result_ptr}, i64 0"
        ));
        let tag = self.load_i64(&tag_ptr);
        let is_yield = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_yield} = icmp eq i64 {tag}, 0"));
        self.fn_ctx
            .emit_cond_br(&is_yield, &body_label, &done_label);

        self.fn_ctx.emit_label(&body_label);
        let value_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{value_ptr} = getelementptr inbounds i64, ptr {result_ptr}, i64 1"
        ));
        let value = self.load_i64(&value_ptr);
        let current_array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{current_array} = load ptr, ptr {array_slot}"));
        let next_array = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{next_array} = call ptr @tsp_array_push(ptr {current_array}, i64 {value})"
        ));
        self.fn_ctx
            .push_inst(&format!("store ptr {next_array}, ptr {array_slot}"));
        self.fn_ctx.emit_br(&loop_label);

        self.fn_ctx.emit_label(&done_label);
        let array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{array} = load ptr, ptr {array_slot}"));
        self.ptrtoint(&array)
    }

    fn emit_thunk_call_with_receiver(
        &mut self,
        thunk_operand: &str,
        receiver_word: &str,
        args: &[MirCallArg],
    ) -> String {
        let has_spread = args.iter().any(|a| matches!(a, MirCallArg::Spread(_)));
        if has_spread {
            let mut arr_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{arr_ptr} = call ptr @tsp_array_empty()"));
            let pushed_recv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{pushed_recv} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {receiver_word})"
            ));
            arr_ptr = pushed_recv;
            for arg in args {
                match arg {
                    MirCallArg::Value(e) => {
                        let v = self.emit_expression(*e);
                        let next = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{next} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {v})"
                        ));
                        arr_ptr = next;
                    }
                    MirCallArg::Spread(e) => {
                        let src_word = self.emit_expression(*e);
                        let src_ptr = self.inttoptr(&src_word);
                        let next = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{next} = call ptr @tsp_array_append_all(ptr {arr_ptr}, ptr {src_ptr})"
                        ));
                        arr_ptr = next;
                    }
                }
            }
            let argc = self.load_i64(&arr_ptr);
            let argv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
            ));
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_operand}(ptr null, i64 {argc}, ptr {argv})"
            ));
            return res;
        }

        let mut vals = Vec::with_capacity(1 + args.len());
        vals.push(receiver_word.to_owned());
        for arg in args {
            let MirCallArg::Value(e) = arg else {
                unreachable!()
            };
            vals.push(self.emit_expression(*e));
        }
        self.fn_ctx.max_indirect_argc = self.fn_ctx.max_indirect_argc.max(vals.len());
        for (index, val) in vals.iter().enumerate() {
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr %call_argv, i64 {index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot}"));
        }
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {thunk_operand}(ptr null, i64 {}, ptr %call_argv)",
            vals.len()
        ));
        res
    }

    fn emit_make_closure(&mut self, function: &str, captures: &[String]) -> String {
        if captures.is_empty() {
            let clos_sym = user_closure_symbol(function);
            return self.ptrtoint(&clos_sym);
        }
        let bytes = 16 + captures.len() * 8;
        let clos_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{clos_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        let thunk_sym = user_thunk_symbol(function);
        self.fn_ctx
            .push_inst(&format!("store ptr {thunk_sym}, ptr {clos_ptr}"));
        let count_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{count_ptr} = getelementptr inbounds i64, ptr {clos_ptr}, i64 1"
        ));
        self.fn_ctx
            .push_inst(&format!("store i64 {}, ptr {count_ptr}", captures.len()));
        for (index, cap_name) in captures.iter().enumerate() {
            let cell_word = self.load_var_cell_word(cap_name);
            let cap_slot = self.fn_ctx.fresh_reg();
            let offset = 2 + index;
            self.fn_ctx.push_inst(&format!(
                "{cap_slot} = getelementptr inbounds i64, ptr {clos_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {cell_word}, ptr {cap_slot}"));
        }
        self.ptrtoint(&clos_ptr)
    }

    fn emit_call(&mut self, callee: mir::MirExprId, args: &[mir::MirExprId]) -> String {
        match self.module.expression(callee).clone() {
            MirExpression::Member { object, property } => {
                let is_console = match self.module.expression(object) {
                    MirExpression::Local { name } => self.console_aliases.contains(name),
                    _ => false,
                };
                if is_console && property == "log" {
                    self.emit_console_log_call(args);
                    return "0".to_owned();
                }
                if property == "push" && args.len() == 1 {
                    if self.expression_value_kind(object) != MirValueKind::Array {
                        self.unsupported("`push` 的目标不是数组");
                        return "0".to_owned();
                    }
                    let arr_word = self.emit_expression(object);
                    let val = self.emit_expression(args[0]);
                    let arr_ptr = self.inttoptr(&arr_word);
                    let grown_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown_ptr} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {val})"
                    ));
                    let grown_word = self.ptrtoint(&grown_ptr);
                    if let MirExpression::Local { name } = self.module.expression(object).clone() {
                        self.store_var(&name, &grown_word);
                    }
                    return grown_word;
                }
                if property == "charAt" && args.len() == 1 {
                    if self.expression_value_kind(object) != MirValueKind::String {
                        self.unsupported("`charAt` 的目标不是字符串");
                        return "0".to_owned();
                    }
                    let recv_word = self.emit_expression(object);
                    let idx = self.emit_expression(args[0]);
                    let recv_ptr = self.inttoptr(&recv_word);
                    let ch_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{ch_ptr} = call ptr @tsp_string_char_at(ptr {recv_ptr}, i64 {idx})"
                    ));
                    return self.ptrtoint(&ch_ptr);
                }
                if property == "toString" && args.len() <= 1 {
                    let val = self.emit_expression(object);
                    let kind = self.expression_value_kind(object);
                    return self.emit_to_string(&val, kind);
                }
                if property == "__slice__" && args.len() == 2 {
                    let obj_kind = self.expression_value_kind(object);
                    if !matches!(obj_kind, MirValueKind::Array | MirValueKind::Unknown) {
                        self.unsupported("`__slice__` 的目标不是数组");
                        return "0".to_owned();
                    }
                    let arr_word = self.emit_expression(object);
                    let start = self.emit_expression(args[0]);
                    let count = self.emit_expression(args[1]);
                    let arr_ptr = self.inttoptr(&arr_word);
                    let sliced_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{sliced_ptr} = call ptr @tsp_array_slice(ptr {arr_ptr}, i64 {start}, i64 {count})"
                    ));
                    return self.ptrtoint(&sliced_ptr);
                }
                if matches!(property.as_str(), "then" | "catch" | "finally") {
                    let recv = self.emit_expression(object);
                    if property == "then" {
                        let onf = match args.first() {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let onr = match args.get(1) {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let res = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_then(i64 {recv}, i64 {onf}, i64 {onr})"
                        ));
                        return res;
                    }
                    if property == "catch" {
                        let onr = match args.first() {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let res = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_then(i64 {recv}, i64 0, i64 {onr})"
                        ));
                        return res;
                    }
                    let onfin = match args.first() {
                        Some(a) => self.emit_expression(*a),
                        None => "0".to_owned(),
                    };
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_promise_finally(i64 {recv}, i64 {onfin})"
                    ));
                    return res;
                }
                if property == "abort" || property == "dispose" {
                    let recv = self.emit_expression(object);
                    let reason = if property == "abort" {
                        match args.first() {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        }
                    } else {
                        "0".to_owned()
                    };
                    self.fn_ctx.push_inst(&format!(
                        "call void @tsp_abort_controller_abort(i64 {recv}, i64 {reason})"
                    ));
                    return "0".to_owned();
                }
                if property == "throwIfAborted" {
                    let recv = self.emit_expression(object);
                    self.fn_ctx.push_inst(&format!(
                        "call void @tsp_abort_signal_throw_if_aborted(i64 {recv})"
                    ));
                    return "0".to_owned();
                }
                if property == "resolve" || property == "reject" {
                    let recv = self.emit_expression(object);
                    let recv_ptr = self.inttoptr(&recv);
                    let offset = if property == "resolve" { 1 } else { 2 };
                    let slot = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{slot} = getelementptr inbounds i64, ptr {recv_ptr}, i64 {offset}"
                    ));
                    let clos_word = self.load_i64(&slot);
                    let call_args: Vec<MirCallArg> =
                        args.iter().copied().map(MirCallArg::Value).collect();
                    return self.emit_closure_call_with_args(&clos_word, &call_args, None);
                }
                self.unsupported("只支持 `Console.log` 和 primitive `toString` 调用");
                "0".to_owned()
            }
            MirExpression::Local { name } => {
                if let Some(op) = name.strip_prefix("$std:") {
                    return self.emit_stdlib_call(op, args);
                }
                // Direct call path for top-level declared functions (not shadowed
                // by a local variable/parameter).
                if self.declared_functions.contains(&name)
                    && !self.fn_ctx.has_local(&name)
                    && !self.module.globals.contains(&name)
                {
                    return self.emit_direct_call(&name, args);
                }
                // Indirect closure call (locals, parameters, arrow functions,
                // captured closures, function expressions).
                let alias_hint = self.module.function_aliases.get(&name).cloned();
                let clos_word = self.load_var_or_fn(&name);
                let call_args: Vec<MirCallArg> =
                    args.iter().copied().map(MirCallArg::Value).collect();
                self.emit_closure_call_with_args(&clos_word, &call_args, alias_hint.as_deref())
            }
            MirExpression::Missing => "0".to_owned(),
            _ => {
                // Arbitrary expression returning a closure (e.g. `makeAdder(10)(5)`).
                let clos_word = self.emit_expression(callee);
                let call_args: Vec<MirCallArg> =
                    args.iter().copied().map(MirCallArg::Value).collect();
                self.emit_closure_call_with_args(&clos_word, &call_args, None)
            }
        }
    }

    fn emit_std_i64(&mut self, func: &str, call_args: &[String]) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {func}({})",
            call_args.join(", ")
        ));
        res
    }

    fn emit_std_ptr(&mut self, func: &str, call_args: &[String]) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call ptr {func}({})",
            call_args.join(", ")
        ));
        self.ptrtoint(&res)
    }

    fn emit_std_void(&mut self, func: &str, call_args: &[String]) {
        self.fn_ctx
            .push_inst(&format!("call void {func}({})", call_args.join(", ")));
    }

    fn std_word(&mut self, args: &[mir::MirExprId], idx: usize, default: &str) -> String {
        match args.get(idx) {
            Some(id) => self.emit_expression(*id),
            None => default.to_owned(),
        }
    }

    fn std_kind_code(&self, args: &[mir::MirExprId], idx: usize) -> &'static str {
        match args.get(idx).map(|id| self.expression_value_kind(*id)) {
            Some(MirValueKind::String) => "2",
            Some(MirValueKind::Float) => "3",
            _ => "1",
        }
    }

    fn std_to_double(&mut self, word: &str, kind: MirValueKind) -> String {
        if kind == MirValueKind::Float {
            self.bitcast_i64_to_double(word)
        } else {
            self.sitofp_i64_to_double(word)
        }
    }

    fn literal_int(&self, id: mir::MirExprId) -> Option<i64> {
        match self.module.expression(id) {
            mir::MirExpression::Literal(mir::MirLiteral::Int(value)) => Some(*value),
            _ => None,
        }
    }

    /// Reads the encoded iterable-shape words appended by MIR lowering.
    fn parse_shape(&self, args: &[mir::MirExprId], mut idx: usize) -> (Vec<i64>, usize) {
        let mut shape = Vec::new();
        if idx >= args.len() {
            return (vec![0], idx);
        }
        let code = self.literal_int(args[idx]).unwrap_or(6);
        shape.push(code);
        idx += 1;
        let extra = match code {
            1 => 2,
            5 => 3,
            _ => 0,
        };
        for _ in 0..extra {
            shape.push(
                args.get(idx)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0),
            );
            idx += 1;
        }
        (shape, idx)
    }

    fn emit_collection_iterator(
        &mut self,
        class_name: &str,
        source_ptr: &str,
        mode: i64,
    ) -> String {
        let (class_id, vtable) = {
            let class = self
                .module
                .classes
                .iter()
                .find(|class| class.name == class_name)
                .unwrap_or_else(|| panic!("missing collection iterator class {class_name}"));
            (class.class_id, user_vtable_symbol(&class.name))
        };
        self.emit_std_i64(
            "@tsp_collection_iterator_init",
            &[
                format!("ptr {source_ptr}"),
                format!("i64 {class_id}"),
                format!("ptr {vtable}"),
                format!("i64 {mode}"),
            ],
        )
    }

    /// Consumes a cursor through `next()` (at `next_slot`) into a fresh array.
    fn emit_iterator_to_array(&mut self, iterator_word: &str, next_slot: i64) -> String {
        let array_slot = self.fn_ctx.alloc_slot();
        let initial = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{initial} = call ptr @tsp_array_empty()"));
        self.fn_ctx
            .push_inst(&format!("store ptr {initial}, ptr {array_slot}"));
        let loop_label = self.fn_ctx.fresh_label("itarr_loop");
        let body_label = self.fn_ctx.fresh_label("itarr_body");
        let done_label = self.fn_ctx.fresh_label("itarr_done");
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&loop_label);
        let res_word =
            self.emit_virtual_call_with_word(iterator_word, next_slot.max(0) as usize, &[]);
        let res_ptr = self.inttoptr(&res_word);
        let tag_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{tag_ptr} = getelementptr inbounds i64, ptr {res_ptr}, i64 0"
        ));
        let tag = self.load_i64(&tag_ptr);
        let is_yield = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_yield} = icmp eq i64 {tag}, 0"));
        self.fn_ctx
            .emit_cond_br(&is_yield, &body_label, &done_label);
        self.fn_ctx.emit_label(&body_label);
        let value_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{value_ptr} = getelementptr inbounds i64, ptr {res_ptr}, i64 1"
        ));
        let value = self.load_i64(&value_ptr);
        let current = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{current} = load ptr, ptr {array_slot}"));
        let next_array = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{next_array} = call ptr @tsp_array_push(ptr {current}, i64 {value})"
        ));
        self.fn_ctx
            .push_inst(&format!("store ptr {next_array}, ptr {array_slot}"));
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&done_label);
        let array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{array} = load ptr, ptr {array_slot}"));
        array
    }

    fn emit_collection_ctor(&mut self, is_map: bool, args: &[mir::MirExprId]) -> String {
        let func = if is_map {
            "@tsp_map_init"
        } else {
            "@tsp_set_init"
        };
        let dest = self.emit_std_ptr(func, &[]);
        let dest_ptr = self.inttoptr(&dest);
        if args.is_empty() || (args.len() == 1 && self.literal_int(args[0]) == Some(0)) {
            return dest;
        }
        let (shape, _) = self.parse_shape(args, 1);
        match shape[0] {
            0 => dest,
            1 => {
                let elemkind = shape.get(1).copied().unwrap_or(1);
                let keykind = shape.get(2).copied().unwrap_or(1);
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            format!("i64 {keykind}"),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            format!("i64 {elemkind}"),
                        ],
                    );
                }
                dest
            }
            2 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.unsupported("Map 构造器的 String 源");
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_string",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            3 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_copy",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_map",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            4 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_set",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_copy",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            5 => {
                let islot = shape.get(1).copied().unwrap_or(-1);
                let nslot = shape.get(2).copied().unwrap_or(0);
                let elemkind = shape.get(3).copied().unwrap_or(1);
                let src = self.emit_expression(args[0]);
                let iter_word = if islot >= 0 {
                    self.emit_virtual_call_with_word(&src, islot as usize, &[])
                } else {
                    src
                };
                let arr_ptr = self.emit_iterator_to_array(&iter_word, nslot);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {arr_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {arr_ptr}"),
                            format!("i64 {elemkind}"),
                        ],
                    );
                }
                dest
            }
            _ => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                }
                dest
            }
        }
    }

    fn emit_map_group_by(&mut self, args: &[mir::MirExprId]) -> String {
        if args.len() < 2 {
            self.unsupported("Map.groupBy 的参数");
            return "0".to_owned();
        }
        let (shape, next) = self.parse_shape(args, 2);
        let keykind = args
            .get(next)
            .and_then(|&arg| self.literal_int(arg))
            .unwrap_or(1);
        let clos = self.std_word(args, 1, "0");
        let arr_ptr = match shape[0] {
            0 => {
                let empty = self.emit_std_ptr("@tsp_map_init", &[]);
                return empty;
            }
            2 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            3 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_map_entries", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            4 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_set_values", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            5 => {
                let islot = shape.get(1).copied().unwrap_or(-1);
                let nslot = shape.get(2).copied().unwrap_or(0);
                let src = self.emit_expression(args[0]);
                let iter_word = if islot >= 0 {
                    self.emit_virtual_call_with_word(&src, islot as usize, &[])
                } else {
                    src
                };
                self.emit_iterator_to_array(&iter_word, nslot)
            }
            _ => {
                let src = self.emit_expression(args[0]);
                self.inttoptr(&src)
            }
        };
        self.emit_std_i64(
            "@tsp_map_group_by_array",
            &[
                format!("ptr {arr_ptr}"),
                format!("i64 {clos}"),
                format!("i64 {keykind}"),
            ],
        )
    }

    fn emit_set_operand(
        &mut self,
        operand: mir::MirExprId,
        code: i64,
        args: &[mir::MirExprId],
    ) -> (String, String, String, String, String, String, String) {
        match code {
            1 | 2 => {
                let word = self.emit_expression(operand);
                let ptr = self.inttoptr(&word);
                let len = self.load_i64(&ptr);
                let kind_off = if code == 1 { 3 } else { 4 };
                let vslot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vslot} = getelementptr inbounds i64, ptr {ptr}, i64 2"
                ));
                let vw = self.load_i64(&vslot);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{vals} = inttoptr i64 {vw} to ptr"));
                let kslot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{kslot} = getelementptr inbounds i64, ptr {ptr}, i64 {kind_off}"
                ));
                let kw = self.load_i64(&kslot);
                let kinds = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{kinds} = inttoptr i64 {kw} to ptr"));
                (
                    vals,
                    kinds,
                    len.clone(),
                    "1".to_owned(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            31..=33 => {
                let elemkind = code - 30;
                let word = self.emit_expression(operand);
                let arr = self.inttoptr(&word);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                (
                    vals,
                    "null".to_owned(),
                    len.clone(),
                    elemkind.to_string(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            4 => {
                let word = self.emit_expression(operand);
                let text = self.inttoptr(&word);
                let arrw = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {text}")]);
                let arr = self.inttoptr(&arrw);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                (
                    vals,
                    "null".to_owned(),
                    len.clone(),
                    "2".to_owned(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            5 => {
                let other_word = self.emit_expression(operand);
                let has_slot = args
                    .get(3)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(-1);
                let explicit_size = match args.get(4).and_then(|&arg| self.literal_int(arg)) {
                    Some(-1) | None => None,
                    Some(_) => args.get(4).map(|&arg| self.emit_expression(arg)),
                };
                let iter_word = match args.get(5) {
                    Some(&call) => self.emit_expression(call),
                    None => "0".to_owned(),
                };
                let next_slot = args
                    .get(6)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0);
                let elemkind = args
                    .get(7)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(1);
                let arr = self.emit_iterator_to_array(&iter_word, next_slot);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                let osize = explicit_size.unwrap_or_else(|| len.clone());
                (
                    vals,
                    "null".to_owned(),
                    len,
                    elemkind.to_string(),
                    osize,
                    other_word,
                    has_slot.to_string(),
                )
            }
            _ => {
                self.unsupported("Set 集合运算的操作数类型");
                (
                    "null".to_owned(),
                    "null".to_owned(),
                    "0".to_owned(),
                    "1".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
        }
    }

    fn emit_set_algebra(&mut self, method: &str, recv: &str, args: &[mir::MirExprId]) -> String {
        let Some(&operand) = args.get(1) else {
            self.unsupported("Set 集合运算的参数");
            return "0".to_owned();
        };
        let code = args
            .get(2)
            .and_then(|&arg| self.literal_int(arg))
            .unwrap_or(0);
        let sp = self.inttoptr(recv);
        let (ovals, okinds, ocount, okind, osize, other_word, has_slot) =
            self.emit_set_operand(operand, code, args);
        let helper = match method {
            "difference" => "@tsp_set_difference_op",
            "intersection" => "@tsp_set_intersection_op",
            "symmetricDifference" => "@tsp_set_symmetric_difference_op",
            "union" => "@tsp_set_union_op",
            "isSubsetOf" => "@tsp_set_is_subset_op",
            "isSupersetOf" => "@tsp_set_is_superset_op",
            _ => "@tsp_set_is_disjoint_op",
        };
        match method {
            "difference" | "isSubsetOf" => self.emit_std_i64(
                helper,
                &[
                    format!("ptr {sp}"),
                    format!("ptr {ovals}"),
                    format!("i64 {ocount}"),
                    format!("i64 {osize}"),
                    format!("i64 {other_word}"),
                    format!("i64 {has_slot}"),
                ],
            ),
            _ => self.emit_std_i64(
                helper,
                &[
                    format!("ptr {sp}"),
                    format!("ptr {ovals}"),
                    format!("ptr {okinds}"),
                    format!("i64 {ocount}"),
                    format!("i64 {okind}"),
                    format!("i64 {osize}"),
                    format!("i64 {other_word}"),
                    format!("i64 {has_slot}"),
                ],
            ),
        }
    }

    fn emit_parse_promise(
        &mut self,
        helper: &str,
        value_args: &[String],
        error_message: &str,
    ) -> String {
        let value_slot = self.fn_ctx.alloc_slot();
        let result_slot = self.fn_ctx.alloc_slot();
        let mut call_args = value_args.to_vec();
        call_args.push(format!("ptr {value_slot}"));
        let status = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{status} = call i64 {helper}({})",
            call_args.join(", ")
        ));
        let ok = self.is_nonzero(&status);
        let success = self.fn_ctx.fresh_label("parse_success");
        let failure = self.fn_ctx.fresh_label("parse_failure");
        let end = self.fn_ctx.fresh_label("parse_end");
        self.fn_ctx.emit_cond_br(&ok, &success, &failure);
        self.fn_ctx.emit_label(&failure);
        let error = self.emit_std_i64(
            "@tsp_error_new",
            &[format!("ptr {error_message}"), "i64 0".to_owned()],
        );
        let rejected = self.emit_std_i64("@tsp_promise_reject", &[format!("i64 {error}")]);
        self.fn_ctx
            .push_inst(&format!("store i64 {rejected}, ptr {result_slot}"));
        self.fn_ctx.emit_br(&end);
        self.fn_ctx.emit_label(&success);
        let value = self.load_i64(&value_slot);
        let fulfilled = self.emit_std_i64("@tsp_promise_resolve", &[format!("i64 {value}")]);
        self.fn_ctx
            .push_inst(&format!("store i64 {fulfilled}, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }

    fn emit_int_parse_promise(&mut self, args: &[mir::MirExprId], min: i64, max: i64) -> String {
        let text = self.std_word(args, 0, "0");
        let kind = args
            .first()
            .map(|id| self.expression_value_kind(*id))
            .unwrap_or(MirValueKind::String);
        let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
            text
        } else {
            self.emit_value_to_string(&text, kind)
        };
        let radix = self.std_word(args, 1, "10");
        let text_ptr = self.inttoptr(&text);
        self.emit_parse_promise(
            "@tsp_parse_int_range_checked",
            &[
                format!("ptr {text_ptr}"),
                format!("i64 {radix}"),
                format!("i64 {min}"),
                format!("i64 {max}"),
            ],
            "@.tsp_invalid_int_str",
        )
    }

    fn emit_std_array_slice(&mut self, arr_word: &str, start_word: &str, end_word: &str) -> String {
        let arr_ptr = self.inttoptr(arr_word);
        let len = self.load_i64(&arr_ptr);
        let neg_s = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{neg_s} = icmp slt i64 {start_word}, 0"));
        let adj_s = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{adj_s} = add i64 {len}, {start_word}"));
        let s1 = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{s1} = select i1 {neg_s}, i64 {adj_s}, i64 {start_word}"
        ));
        let s_lt0 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s_lt0} = icmp slt i64 {s1}, 0"));
        let s2 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s2} = select i1 {s_lt0}, i64 0, i64 {s1}"));
        let s_gt = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s_gt} = icmp sgt i64 {s2}, {len}"));
        let s3 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{s3} = select i1 {s_gt}, i64 {len}, i64 {s2}"));
        let neg_e = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{neg_e} = icmp slt i64 {end_word}, 0"));
        let adj_e = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{adj_e} = add i64 {len}, {end_word}"));
        let e1 = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{e1} = select i1 {neg_e}, i64 {adj_e}, i64 {end_word}"
        ));
        let e_lt0 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e_lt0} = icmp slt i64 {e1}, 0"));
        let e2 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e2} = select i1 {e_lt0}, i64 0, i64 {e1}"));
        let e_gt = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e_gt} = icmp sgt i64 {e2}, {len}"));
        let e3 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{e3} = select i1 {e_gt}, i64 {len}, i64 {e2}"));
        let less = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{less} = icmp slt i64 {e3}, {s3}"));
        let diff = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{diff} = sub i64 {e3}, {s3}"));
        let count = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{count} = select i1 {less}, i64 0, i64 {diff}"));
        let res_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res_ptr} = call ptr @tsp_array_slice(ptr {arr_ptr}, i64 {s3}, i64 {count})"
        ));
        self.ptrtoint(&res_ptr)
    }

    fn emit_stdlib_call(&mut self, op: &str, args: &[mir::MirExprId]) -> String {
        for prefix in [
            "Int_Int8_",
            "Int_Int16_",
            "Int_Int32_",
            "Int_UInt8_",
            "Int_UInt16_",
            "Int_UInt32_",
            "Int_UInt64_",
        ] {
            if let Some(method) = op.strip_prefix(prefix) {
                if method == "getMinValue" || method == "getMaxValue" {
                    let (min, max) = match &op[..op.len() - method.len() - 1] {
                        "Int_Int8" => (-128, 127),
                        "Int_Int16" => (-32768, 32767),
                        "Int_Int32" => (-2147483648, 2147483647),
                        "Int_UInt8" => (0, 255),
                        "Int_UInt16" => (0, 65535),
                        "Int_UInt32" => (0, 4294967295),
                        "Int_UInt64" => (0, i64::MAX),
                        _ => unreachable!(),
                    };
                    return if method == "getMinValue" {
                        min.to_string()
                    } else {
                        max.to_string()
                    };
                }
                if method == "parse" {
                    let (min, max) = match &op[..op.len() - method.len() - 1] {
                        "Int_Int8" => (-128, 127),
                        "Int_Int16" => (-32768, 32767),
                        "Int_Int32" => (-2147483648, 2147483647),
                        "Int_UInt8" => (0, 255),
                        "Int_UInt16" => (0, 65535),
                        "Int_UInt32" => (0, 4294967295),
                        "Int_UInt64" => (0, i64::MAX),
                        _ => unreachable!(),
                    };
                    return self.emit_int_parse_promise(args, min, max);
                }
                return self.emit_stdlib_call(&format!("Int_{method}"), args);
            }
        }
        if let Some(method) = op.strip_prefix("Float_Float32_") {
            if matches!(
                method,
                "getEpsilon"
                    | "getMinValue"
                    | "getMaxValue"
                    | "getNaN"
                    | "getPositiveInfinity"
                    | "getNegativeInfinity"
            ) {
                let value = match method {
                    "getEpsilon" => f32::EPSILON as f64,
                    "getMinValue" => f32::from_bits(1) as f64,
                    "getMaxValue" => f32::MAX as f64,
                    "getNaN" => f32::NAN as f64,
                    "getPositiveInfinity" => f32::INFINITY as f64,
                    "getNegativeInfinity" => f32::NEG_INFINITY as f64,
                    _ => unreachable!(),
                };
                return (value.to_bits() as i64).to_string();
            }
            if method == "parse" {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_float32_checked",
                    &[format!("ptr {text_ptr}")],
                    "@.tsp_invalid_float_str",
                );
            }
            return self.emit_stdlib_call(&format!("Float_{method}"), args);
        }
        // Static constants
        match op {
            "Math_PI" => return (std::f64::consts::PI.to_bits() as i64).to_string(),
            "Math_E" => return (std::f64::consts::E.to_bits() as i64).to_string(),
            "Math_LN2" => return (std::f64::consts::LN_2.to_bits() as i64).to_string(),
            "Math_LN10" => return (std::f64::consts::LN_10.to_bits() as i64).to_string(),
            "Math_SQRT2" => return (std::f64::consts::SQRT_2.to_bits() as i64).to_string(),
            "Float_getNaN" => return (f64::NAN.to_bits() as i64).to_string(),
            "Float_getPositiveInfinity" => return (f64::INFINITY.to_bits() as i64).to_string(),
            "Float_getNegativeInfinity" => return (f64::NEG_INFINITY.to_bits() as i64).to_string(),
            "Float_getEpsilon" => return (f64::EPSILON.to_bits() as i64).to_string(),
            "Float_getMaxValue" => return (f64::MAX.to_bits() as i64).to_string(),
            "Float_getMinValue" => return (f64::from_bits(1).to_bits() as i64).to_string(),
            "Int_getMinValue" => return i64::MIN.to_string(),
            "Int_getMaxValue" => return i64::MAX.to_string(),
            _ => {}
        }
        if let Some(sym) = op.strip_prefix("Symbol_") {
            let idx = match sym {
                "asyncIterator" => 0,
                "hasInstance" => 1,
                "isConcatSpreadable" => 2,
                "iterator" => 3,
                "match" => 4,
                "matchAll" => 5,
                "replace" => 6,
                "search" => 7,
                "species" => 8,
                "split" => 9,
                "toPrimitive" => 10,
                "toStringTag" => 11,
                "unscopables" => 12,
                _ => {
                    if sym == "toString" {
                        let recv = self.std_word(args, 0, "0");
                        let _rp = self.inttoptr(&recv);
                        return self
                            .emit_std_ptr("@tsp_symbol_to_string", &[format!("i64 {recv}")]);
                    } else if sym == "valueOf" {
                        return self.std_word(args, 0, "0");
                    } else if sym == "description" {
                        let recv = self.std_word(args, 0, "0");
                        let _ = self.inttoptr(&recv);
                        return self.emit_std_ptr("@tsp_symbol_desc", &[format!("i64 {recv}")]);
                    }
                    return "0".to_owned();
                }
            };
            return self.emit_std_i64(
                "@tsp_symbol_wellknown",
                &[format!("i64 {idx}"), "ptr null".to_owned()],
            );
        }
        if let Some(fname) = op.strip_prefix("Math_") {
            if fname == "clz32" || fname == "imul" {
                let a = self.std_word(args, 0, "0");
                let b = self.std_word(args, 1, "0");
                if fname == "imul" {
                    let a32 = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{a32} = trunc i64 {a} to i32"));
                    let b32 = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{b32} = trunc i64 {b} to i32"));
                    let product32 = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{product32} = mul i32 {a32}, {b32}"));
                    let result = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{result} = sext i32 {product32} to i64"));
                    return result;
                }
                let a32 = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{a32} = trunc i64 {a} to i32"));
                let lz = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{lz} = call i32 @llvm.ctlz.i32(i32 {a32}, i1 false)"
                ));
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = zext i32 {lz} to i64"));
                return res;
            }
            if fname == "random" {
                return self.emit_std_i64("@tsp_math_rand_bits", &[]);
            }
            if fname == "min" || fname == "max" {
                let is_min = fname == "min";
                let init_bits = if is_min {
                    f64::INFINITY.to_bits() as i64
                } else {
                    f64::NEG_INFINITY.to_bits() as i64
                };
                if args.is_empty() {
                    return init_bits.to_string();
                }
                let first = args[0];
                let fw = self.emit_expression(first);
                let fk = self.expression_value_kind(first);
                let mut acc = self.std_to_double(&fw, fk);
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let d = self.std_to_double(&w, k);
                    let cmp = self.fn_ctx.fresh_reg();
                    let pred = if is_min { "olt" } else { "ogt" };
                    self.fn_ctx
                        .push_inst(&format!("{cmp} = fcmp {pred} double {d}, {acc}"));
                    let nacc = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{nacc} = select i1 {cmp}, double {d}, double {acc}"
                    ));
                    acc = nacc;
                }
                return self.bitcast_double_to_i64(&acc);
            }
            if fname == "hypot" {
                if args.is_empty() {
                    return "0".to_owned();
                }
                let mut sum = "0.0".to_owned();
                for &arg in args {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let d = self.std_to_double(&w, k);
                    let sq = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{sq} = fmul double {d}, {d}"));
                    let ns = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{ns} = fadd double {sum}, {sq}"));
                    sum = ns;
                }
                let root = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{root} = call double @sqrt(double {sum})"));
                return self.bitcast_double_to_i64(&root);
            }
            if fname == "abs" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let d = self.std_to_double(&w, k);
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double @fabs(double {d})"));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "sign" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let d = self.std_to_double(&w, k);
                let pos = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{pos} = fcmp ogt double {d}, 0.0"));
                let neg = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{neg} = fcmp olt double {d}, 0.0"));
                let p1 = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{p1} = select i1 {pos}, double 1.0, double {d}"));
                let p2 = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{p2} = select i1 {neg}, double -1.0, double {p1}"));
                return self.bitcast_double_to_i64(&p2);
            }
            if fname == "round" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let d = self.std_to_double(&w, k);
                let shifted = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{shifted} = fadd double {d}, 5.0e-1"));
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double @floor(double {shifted})"));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "trunc" {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let d = self.std_to_double(&w, k);
                let fl = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{fl} = call double @floor(double {d})"));
                let ce = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{ce} = call double @ceil(double {d})"));
                let neg = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{neg} = fcmp olt double {d}, 0.0"));
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = select i1 {neg}, double {ce}, double {fl}"));
                return self.bitcast_double_to_i64(&r);
            }
            let unary_map: &[(&str, &str)] = &[
                ("floor", "@floor"),
                ("ceil", "@ceil"),
                ("sqrt", "@sqrt"),
                ("cbrt", "@cbrt"),
                ("sin", "@sin"),
                ("cos", "@cos"),
                ("tan", "@tan"),
                ("asin", "@asin"),
                ("acos", "@acos"),
                ("atan", "@atan"),
                ("log", "@log"),
                ("log2", "@log2"),
                ("log10", "@log10"),
                ("exp", "@exp"),
            ];
            if let Some(&(_, f)) = unary_map.iter().find(|(n, _)| *n == fname) {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let d = self.std_to_double(&w, k);
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double {f}(double {d})"));
                return self.bitcast_double_to_i64(&r);
            }
            if fname == "pow" || fname == "atan2" {
                let wa = self.std_word(args, 0, "0");
                let ka = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let wb = self.std_word(args, 1, "0");
                let kb = args
                    .get(1)
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                let da = self.std_to_double(&wa, ka);
                let db = self.std_to_double(&wb, kb);
                let f = if fname == "pow" { "@pow" } else { "@atan2" };
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{r} = call double {f}(double {da}, double {db})"));
                return self.bitcast_double_to_i64(&r);
            }
            return "0".to_owned();
        }
        match op {
            "Int_parse" => {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let radix = self.std_word(args, 1, "10");
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_int_checked",
                    &[format!("ptr {text_ptr}"), format!("i64 {radix}")],
                    "@.tsp_invalid_int_str",
                );
            }
            "Float_parse" => {
                let text = self.std_word(args, 0, "0");
                let kind = args
                    .first()
                    .map(|id| self.expression_value_kind(*id))
                    .unwrap_or(MirValueKind::String);
                let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
                    text
                } else {
                    self.emit_value_to_string(&text, kind)
                };
                let text_ptr = self.inttoptr(&text);
                return self.emit_parse_promise(
                    "@tsp_parse_float_checked",
                    &[format!("ptr {text_ptr}")],
                    "@.tsp_invalid_float_str",
                );
            }
            "RegExp_parse" => {
                let pattern = self.std_word(args, 0, "0");
                let flags = self.std_word(args, 1, "0");
                let pattern_ptr = self.inttoptr(&pattern);
                let flags_ptr = self.inttoptr(&flags);
                return self.emit_parse_promise(
                    "@tsp_regexp_parse_checked",
                    &[format!("ptr {pattern_ptr}"), format!("ptr {flags_ptr}")],
                    "@.tsp_invalid_regexp_str",
                );
            }
            "RegExp_escape" => {
                let text = self.std_word(args, 0, "0");
                let ptr = self.inttoptr(&text);
                return self.emit_std_ptr("@tsp_regexp_escape", &[format!("ptr {ptr}")]);
            }
            "Console_log" | "Console_info" | "Console_debug" | "Console_warn" | "Console_error" => {
                self.emit_console_log_call(args);
                return "0".to_owned();
            }
            "String" => {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::String);
                return match k {
                    MirValueKind::String | MirValueKind::Unknown => w,
                    MirValueKind::Int => {
                        self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {w}")])
                    }
                    MirValueKind::Float => {
                        let d = self.bitcast_i64_to_double(&w);
                        self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")])
                    }
                    MirValueKind::Boolean => {
                        let is_t = self.is_nonzero(&w);
                        let p = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{p} = select i1 {is_t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                        ));
                        self.ptrtoint(&p)
                    }
                    MirValueKind::Null => self.ptrtoint("@.tsp_null_str"),
                    MirValueKind::Undefined => self.ptrtoint("@.tsp_undefined_str"),
                    MirValueKind::Array => self.emit_value_to_string(&w, MirValueKind::Array),
                };
            }
            "Boolean" => {
                let w = self.std_word(args, 0, "0");
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Boolean);
                return match k {
                    MirValueKind::String | MirValueKind::Unknown => {
                        let p = self.inttoptr(&w);
                        let len = self.emit_std_i64("@tsp_strlen", &[format!("ptr {p}")]);
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{nz} = icmp ne i64 {len}, 0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                    MirValueKind::Float => {
                        let d = self.bitcast_i64_to_double(&w);
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{nz} = fcmp one double {d}, 0.0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                    MirValueKind::Null | MirValueKind::Undefined => "0".to_owned(),
                    MirValueKind::Boolean => w,
                    _ => {
                        let nz = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{nz} = icmp ne i64 {w}, 0"));
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!("{r} = zext i1 {nz} to i64"));
                        r
                    }
                };
            }
            "Symbol" => {
                let desc = if let Some(id) = args.first() {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    let s = self.emit_to_string(&w, k);
                    let p = self.inttoptr(&s);
                    format!("ptr {p}")
                } else {
                    "ptr null".to_owned()
                };
                return self.emit_std_i64("@tsp_symbol_new", &[desc]);
            }
            "Error" => {
                let msg = if let Some(id) = args.first() {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    if k == MirValueKind::String || k == MirValueKind::Unknown {
                        let p = self.inttoptr(&w);
                        format!("ptr {p}")
                    } else {
                        let s = self.emit_value_to_string(&w, k);
                        let p = self.inttoptr(&s);
                        format!("ptr {p}")
                    }
                } else {
                    "ptr @.tsp_empty_str".to_owned()
                };
                let cause = if args.get(1).is_some() {
                    self.std_word(args, 1, "0")
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64("@tsp_error_new", &[msg, format!("i64 {cause}")]);
            }
            "Map" | "Set" => {
                return self.emit_collection_ctor(op == "Map", args);
            }
            "Promise_try" => {
                let callback = self.std_word(args, 0, "0");
                let rest: Vec<String> = args[1..]
                    .iter()
                    .map(|id| self.emit_expression(*id))
                    .collect();
                let argc = rest.len();
                let argv = if rest.is_empty() {
                    "null".to_owned()
                } else {
                    let arr_word = self.emit_word_array(&rest);
                    let arr_ptr = self.inttoptr(&arr_word);
                    let first = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{first} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
                    ));
                    first
                };
                return self.emit_std_i64(
                    "@tsp_promise_try",
                    &[
                        format!("i64 {callback}"),
                        format!("ptr {argv}"),
                        format!("i64 {argc}"),
                    ],
                );
            }
            "Map_groupBy" => {
                return self.emit_map_group_by(args);
            }
            "ArrayBuffer" => {
                let len = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_ab_new", &[format!("i64 {len}")]);
            }
            "DataView" => {
                let buf = self.std_word(args, 0, "0");
                let off = self.std_word(args, 1, "0");
                let len = self.std_word(args, 2, "-1");
                return self.emit_std_i64(
                    "@tsp_dv_new",
                    &[
                        format!("i64 {buf}"),
                        format!("i64 {off}"),
                        format!("i64 {len}"),
                    ],
                );
            }
            "Object_is" => {
                let aw = self.std_word(args, 0, "0");
                let bw = self.std_word(args, 1, "0");
                let ak = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Unknown);
                let bk = args
                    .get(1)
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Unknown);
                if ak == MirValueKind::Float && bk == MirValueKind::Float {
                    return self.emit_std_i64(
                        "@tsp_object_is_float",
                        &[format!("i64 {aw}"), format!("i64 {bw}")],
                    );
                }
                if ak == MirValueKind::String && bk == MirValueKind::String {
                    return self.emit_string_compare("==", &aw, &bw);
                }
                let eq = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{eq} = icmp eq i64 {aw}, {bw}"));
                let r = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!("{r} = zext i1 {eq} to i64"));
                return r;
            }
            "Array_isArray" => {
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Unknown);
                if k == MirValueKind::Array {
                    return "1".to_owned();
                }
                if matches!(
                    k,
                    MirValueKind::String
                        | MirValueKind::Int
                        | MirValueKind::Float
                        | MirValueKind::Boolean
                        | MirValueKind::Null
                        | MirValueKind::Undefined
                ) {
                    return "0".to_owned();
                }
                let w = self.std_word(args, 0, "0");
                return self.emit_std_i64("@tsp_str_is_array", &[format!("i64 {w}")]);
            }
            "Array_of" => {
                let arr_word = self.emit_array_literal(args);
                return arr_word;
            }
            "Array_fromAsync" => {
                let (shape, _) = self.parse_shape(args, 2);
                let has_mapper = args
                    .get(1)
                    .copied()
                    .map(|arg| {
                        !matches!(
                            self.expression_value_kind(arg),
                            MirValueKind::Undefined | MirValueKind::Null
                        )
                    })
                    .unwrap_or(false);
                let mapper_word = if has_mapper {
                    self.std_word(args, 1, "0")
                } else {
                    "0".to_owned()
                };
                let has_word = if has_mapper { "1" } else { "0" };
                let array_helper = |this: &mut Self, arr_ptr: &str| {
                    this.emit_std_i64(
                        "@tsp_array_from_async_array",
                        &[
                            format!("ptr {arr_ptr}"),
                            format!("i64 {mapper_word}"),
                            format!("i64 {has_word}"),
                        ],
                    )
                };
                match shape[0] {
                    0 => {
                        let empty = self.emit_std_ptr("@tsp_array_empty", &[]);
                        return self
                            .emit_std_i64("@tsp_promise_resolve", &[format!("i64 {empty}")]);
                    }
                    2 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    3 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_map_entries", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    4 => {
                        let src = self.emit_expression(args[0]);
                        let sp = self.inttoptr(&src);
                        let arr = self.emit_std_ptr("@tsp_set_values", &[format!("ptr {sp}")]);
                        let ap = self.inttoptr(&arr);
                        return array_helper(self, &ap);
                    }
                    5 => {
                        let islot = shape.get(1).copied().unwrap_or(-1);
                        let nslot = shape.get(2).copied().unwrap_or(0);
                        let src = self.emit_expression(args[0]);
                        let iter_word = if islot >= 0 {
                            self.emit_virtual_call_with_word(&src, islot as usize, &[])
                        } else {
                            src
                        };
                        return self.emit_std_i64(
                            "@tsp_array_from_async_iter",
                            &[
                                format!("i64 {iter_word}"),
                                format!("i64 {nslot}"),
                                format!("i64 {mapper_word}"),
                                format!("i64 {has_word}"),
                            ],
                        );
                    }
                    _ => {
                        let src = self.emit_expression(args[0]);
                        let ap = self.inttoptr(&src);
                        return array_helper(self, &ap);
                    }
                }
            }
            "Array_from" => {
                let k = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Array);
                let w = self.std_word(args, 0, "0");
                let source = if k == MirValueKind::String {
                    let p = self.inttoptr(&w);
                    self.emit_std_ptr(
                        "@tsp_string_split",
                        &[
                            format!("ptr {p}"),
                            "ptr null".to_owned(),
                            "i64 -1".to_owned(),
                        ],
                    )
                } else {
                    let p = self.inttoptr(&w);
                    self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")])
                };
                let mapper = args
                    .get(1)
                    .copied()
                    .filter(|arg| self.expression_value_kind(*arg) != MirValueKind::Undefined);
                if let Some(mapper) = mapper {
                    let clos = self.std_word(&[mapper], 0, "0");
                    let sp = self.inttoptr(&source);
                    return self.emit_std_ptr(
                        "@tsp_array_from_map",
                        &[format!("ptr {sp}"), format!("i64 {clos}")],
                    );
                }
                return source;
            }
            "JSON_stringify" => {
                if let Some(first) = args.first().copied() {
                    return self.emit_json_value(first);
                }
                return self.ptrtoint("@.tsp_null_str");
            }
            "JSON_parse" => {
                let w = self.std_word(args, 0, "0");
                let p = self.inttoptr(&w);
                return self.emit_std_i64("@tsp_json_parse", &[format!("ptr {p}")]);
            }
            "String_fromCharCode" => {
                let values = self.emit_array_literal(args);
                let values_ptr = self.inttoptr(&values);
                return self.emit_std_ptr(
                    "@tsp_string_from_char_codes",
                    &[format!("ptr {values_ptr}")],
                );
            }
            "String_fromCodePoint" => {
                let mut acc = self.ptrtoint("@.tsp_empty_str");
                for &arg in args {
                    let value = self.emit_expression(arg);
                    let code_point =
                        self.emit_std_ptr("@tsp_string_from_code_point", &[format!("i64 {value}")]);
                    acc = self.emit_string_concat(&acc, &code_point);
                }
                return acc;
            }
            "String_raw" => {
                let Some(&template) = args.first() else {
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let Some(template_class) = self
                    .module
                    .expression_class_names
                    .get(template.index())
                    .cloned()
                    .flatten()
                else {
                    self.unsupported("String.raw 的模板对象");
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let Some(layout) = self
                    .module
                    .classes
                    .iter()
                    .find(|class| class.name == template_class)
                else {
                    self.unsupported("String.raw 的模板对象");
                    return self.ptrtoint("@.tsp_empty_str");
                };
                let template_word = self.emit_expression(template);
                let (raw_word, raw_kind, raw_class) =
                    if let Some((_, raw_slot, raw_kind, raw_class)) = layout
                        .field_layout
                        .iter()
                        .find(|(name, _, _, _)| name == "raw")
                    {
                        let template_ptr = self.inttoptr(&template_word);
                        let raw_slot_ptr = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                        "{raw_slot_ptr} = getelementptr inbounds i64, ptr {template_ptr}, i64 {}",
                        2 + raw_slot
                    ));
                        (self.load_i64(&raw_slot_ptr), *raw_kind, raw_class.clone())
                    } else {
                        let getter_name = format!("{template_class}$get$raw");
                        let Some(raw_slot) = layout
                            .vtable_methods
                            .iter()
                            .position(|name| name == &getter_name)
                        else {
                            self.unsupported("String.raw 的模板对象缺少 raw 字段");
                            return self.ptrtoint("@.tsp_empty_str");
                        };
                        (
                            self.emit_virtual_call_with_word(&template_word, raw_slot, &[]),
                            self.module
                                .function_return_kinds
                                .get(&getter_name)
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            self.module
                                .function_return_classes
                                .get(&getter_name)
                                .cloned(),
                        )
                    };
                let raw_ptr = self.inttoptr(&raw_word);
                let (raw_mode, length_thunk, get_thunk) = if raw_kind == MirValueKind::Array {
                    ("1".to_owned(), "null".to_owned(), "null".to_owned())
                } else if let Some(raw_class) = raw_class {
                    let Some(raw_layout) = self
                        .module
                        .classes
                        .iter()
                        .find(|class| class.name == raw_class)
                    else {
                        self.unsupported("String.raw 的 raw 源类型");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let length_name = format!("{raw_class}$get$length");
                    let Some(length_slot) = raw_layout
                        .vtable_methods
                        .iter()
                        .position(|name| name == &length_name)
                    else {
                        self.unsupported("String.raw 的 raw 源缺少 length");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let get_name = format!("{raw_class}$get");
                    let Some(get_slot) = raw_layout
                        .vtable_methods
                        .iter()
                        .position(|name| name == &get_name)
                    else {
                        self.unsupported("String.raw 的 raw 源缺少 get");
                        return self.ptrtoint("@.tsp_empty_str");
                    };
                    let vtable_slot = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{vtable_slot} = getelementptr inbounds i64, ptr {raw_ptr}, i64 1"
                    ));
                    let vtable = self.load_ptr(&vtable_slot);
                    let length_slot_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{length_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {length_slot}"
                    ));
                    let length_thunk = self.load_ptr(&length_slot_ptr);
                    let get_slot_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{get_slot_ptr} = getelementptr inbounds ptr, ptr {vtable}, i64 {get_slot}"
                    ));
                    let get_thunk = self.load_ptr(&get_slot_ptr);
                    ("0".to_owned(), length_thunk, get_thunk)
                } else {
                    self.unsupported("String.raw 的 raw 源类型");
                    return self.ptrtoint("@.tsp_empty_str");
                };

                let substitutions = args[1..]
                    .iter()
                    .map(|&arg| {
                        let value = self.emit_expression(arg);
                        self.emit_value_to_string(&value, self.expression_value_kind(arg))
                    })
                    .collect::<Vec<_>>();
                let substitutions_word = self.emit_word_array(&substitutions);
                let substitutions_ptr = self.inttoptr(&substitutions_word);
                return self.emit_std_ptr(
                    "@tsp_string_raw",
                    &[
                        format!("ptr {raw_ptr}"),
                        format!("i64 {raw_mode}"),
                        format!("ptr {length_thunk}"),
                        format!("ptr {get_thunk}"),
                        format!("ptr {substitutions_ptr}"),
                    ],
                );
            }
            "ta_get" => {
                let ta = self.std_word(args, 0, "0");
                let idx = self.std_word(args, 1, "0");
                return self
                    .emit_std_i64("@tsp_ta_get", &[format!("i64 {ta}"), format!("i64 {idx}")]);
            }
            "ta_set" => {
                let ta = self.std_word(args, 0, "0");
                let idx = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                self.emit_std_void(
                    "@tsp_ta_set",
                    &[
                        format!("i64 {ta}"),
                        format!("i64 {idx}"),
                        format!("i64 {val}"),
                    ],
                );
                return val;
            }
            _ => {}
        }
        // Typed array constructors
        let (base_name, suffix) = if let Some(base) = op.strip_suffix("_fromarrf") {
            (base, "_fromarrf")
        } else if let Some(base) = op.strip_suffix("_fromarr") {
            (base, "_fromarr")
        } else if let Some(base) = op.strip_suffix("_frombuf") {
            (base, "_frombuf")
        } else if let Some(base) = op.strip_suffix("_len") {
            (base, "_len")
        } else {
            (op, "")
        };
        let ta_code = match base_name {
            "Int8Array" => Some(0i64),
            "Uint8Array" => Some(1),
            "Uint8ClampedArray" => Some(2),
            "Int16Array" => Some(3),
            "Uint16Array" => Some(4),
            "Int32Array" => Some(5),
            "Uint32Array" => Some(6),
            "Float32Array" => Some(7),
            "Float64Array" => Some(8),
            _ => None,
        };
        if let Some(code) = ta_code {
            match suffix {
                "_fromarr" | "_fromarrf" => {
                    let arrw = self.std_word(args, 0, "0");
                    let helper = if suffix == "_fromarrf" {
                        "@tsp_ta_from_array_float"
                    } else {
                        "@tsp_ta_from_array"
                    };
                    return self
                        .emit_std_i64(helper, &[format!("i64 {code}"), format!("i64 {arrw}")]);
                }
                "_frombuf" => {
                    let bufw = self.std_word(args, 0, "0");
                    let off = self.std_word(args, 1, "0");
                    let len = self.std_word(args, 2, "-1");
                    return self.emit_std_i64(
                        "@tsp_ta_from_buffer",
                        &[
                            format!("i64 {code}"),
                            format!("i64 {bufw}"),
                            format!("i64 {off}"),
                            format!("i64 {len}"),
                        ],
                    );
                }
                _ => {
                    let len = self.std_word(args, 0, "0");
                    return self.emit_std_i64(
                        "@tsp_ta_new",
                        &[format!("i64 {code}"), format!("i64 {len}")],
                    );
                }
            }
        }
        // Instance methods: split receiver name and method
        if let Some((recv_kind, method)) = op.split_once('_') {
            return self.emit_stdlib_instance(recv_kind, method, args);
        }
        "0".to_owned()
    }

    fn emit_json_value(&mut self, id: mir::MirExprId) -> String {
        let expr = self.module.expression(id).clone();
        match &expr {
            mir::MirExpression::Literal(mir::MirLiteral::String(s)) => {
                let sym = self.strings.intern(s);
                let w = self.ptrtoint(&sym);
                let p = self.inttoptr(&w);
                return self.emit_std_ptr("@tsp_json_quote", &[format!("ptr {p}")]);
            }
            mir::MirExpression::Literal(mir::MirLiteral::Null)
            | mir::MirExpression::Literal(mir::MirLiteral::Undefined) => {
                return self.ptrtoint("@.tsp_null_str");
            }
            mir::MirExpression::ArrayLiteral { elements, .. } => {
                let mut acc = self.ptrtoint("@.tsp_json_lbrack");
                for (i, &el) in elements.iter().enumerate() {
                    if i > 0 {
                        let comma = self.strings.intern(",");
                        let cw = self.ptrtoint(&comma);
                        acc = self.emit_string_concat(&acc, &cw);
                    }
                    let item = self.emit_json_value(el);
                    acc = self.emit_string_concat(&acc, &item);
                }
                let rb = self.ptrtoint("@.tsp_json_rbrack");
                return self.emit_string_concat(&acc, &rb);
            }
            _ => {}
        }
        let kind = self.expression_value_kind(id);
        if kind == MirValueKind::String {
            let w = self.emit_expression(id);
            let p = self.inttoptr(&w);
            return self.emit_std_ptr("@tsp_json_quote", &[format!("ptr {p}")]);
        }
        if kind == MirValueKind::Float {
            let w = self.emit_expression(id);
            let d = self.bitcast_i64_to_double(&w);
            let p = self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")]);
            return p;
        }
        if kind == MirValueKind::Int {
            let w = self.emit_expression(id);
            return self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {w}")]);
        }
        if kind == MirValueKind::Boolean {
            let w = self.emit_expression(id);
            let t = self.is_nonzero(&w);
            let p = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{p} = select i1 {t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
            ));
            return self.ptrtoint(&p);
        }
        if kind == MirValueKind::Null {
            return self.ptrtoint("@.tsp_null_str");
        }
        // Class instance serialization.
        if let Some(cls_name) = self
            .module
            .expression_class_names
            .get(id.index())
            .cloned()
            .flatten()
        {
            if let Some(info) = self
                .module
                .classes
                .iter()
                .find(|c| c.name == cls_name)
                .cloned()
            {
                let obj_word = self.emit_expression(id);
                let obj_ptr = self.inttoptr(&obj_word);
                let mut acc = self.ptrtoint("@.tsp_json_lbrace");
                for (i, (fname, slot, fkind, _)) in info.field_layout.iter().enumerate() {
                    if *fkind == MirValueKind::Unknown && *fkind != MirValueKind::String {
                        // still try primitive load
                    }
                    if i > 0 {
                        let comma = self.strings.intern(",");
                        let cw = self.ptrtoint(&comma);
                        acc = self.emit_string_concat(&acc, &cw);
                    }
                    let key = format!("\"{}\":", fname);
                    let key_sym = self.strings.intern(&key);
                    let kw = self.ptrtoint(&key_sym);
                    acc = self.emit_string_concat(&acc, &kw);
                    let slotp = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{slotp} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {}",
                        2 + slot
                    ));
                    let fw = self.load_i64(&slotp);
                    let rendered = match fkind {
                        MirValueKind::String => {
                            let fp = self.inttoptr(&fw);
                            self.emit_std_ptr("@tsp_json_quote", &[format!("ptr {fp}")])
                        }
                        MirValueKind::Float => {
                            let d = self.bitcast_i64_to_double(&fw);
                            self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")])
                        }
                        MirValueKind::Boolean => {
                            let t = self.is_nonzero(&fw);
                            let p = self.fn_ctx.fresh_reg();
                            self.fn_ctx.push_inst(&format!(
                                "{p} = select i1 {t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                            ));
                            self.ptrtoint(&p)
                        }
                        MirValueKind::Null => self.ptrtoint("@.tsp_null_str"),
                        _ => self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {fw}")]),
                    };
                    acc = self.emit_string_concat(&acc, &rendered);
                }
                let rb = self.ptrtoint("@.tsp_json_rbrace");
                return self.emit_string_concat(&acc, &rb);
            }
        }
        let lbrace = self.ptrtoint("@.tsp_json_lbrace");
        let rbrace = self.ptrtoint("@.tsp_json_rbrace");
        let _ = self.emit_string_concat(&lbrace, &rbrace);
        self.ptrtoint("@.tsp_null_str")
    }

    fn emit_stdlib_instance(
        &mut self,
        recv_kind: &str,
        method: &str,
        args: &[mir::MirExprId],
    ) -> String {
        let recv = self.std_word(args, 0, "0");
        match (recv_kind, method) {
            ("ArrayIterator", "next") => {
                return self.emit_std_i64("@tsp_array_iterator_next", &[format!("i64 {recv}")]);
            }
            ("MapIterator", "next") => {
                return self.emit_std_i64("@tsp_map_iterator_next", &[format!("i64 {recv}")]);
            }
            ("SetIterator", "next") => {
                return self.emit_std_i64("@tsp_set_iterator_next", &[format!("i64 {recv}")]);
            }
            ("Iterator", "self") => return recv,
            ("Generator", "trap_reentrant") => {
                self.emit_std_void("@tsp_generator_trap_reentrant", &[]);
                return "0".to_owned();
            }
            ("ArrayIterator" | "MapIterator" | "SetIterator", "dispose") => {
                return self
                    .emit_std_i64("@tsp_collection_iterator_dispose", &[format!("i64 {recv}")]);
            }
            ("Array", "keys" | "values" | "entries" | "iterator") => {
                let arr = self.inttoptr(&recv);
                let mode = match method {
                    "keys" => 0,
                    "values" | "iterator" => 1,
                    _ => 2,
                };
                return self.emit_collection_iterator("$ArrayIterator", &arr, mode);
            }
            ("Map", "keys" | "values" | "entries" | "iterator") => {
                let mp = self.inttoptr(&recv);
                let mode = match method {
                    "keys" => 0,
                    "values" => 1,
                    _ => 2,
                };
                return self.emit_collection_iterator("$MapIterator", &mp, mode);
            }
            ("Set", "keys" | "values" | "entries" | "iterator") => {
                let sp = self.inttoptr(&recv);
                let mode = if method == "entries" { 2 } else { 1 };
                return self.emit_collection_iterator("$SetIterator", &sp, mode);
            }
            ("Map", "getOrInsert") => {
                let key = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_get_or_insert_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "getOrInsertComputed") => {
                let key = self.std_word(args, 1, "0");
                let clos = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_get_or_insert_computed_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {kind}"),
                        format!("i64 {clos}"),
                    ],
                );
            }
            (
                "Set",
                "difference"
                | "intersection"
                | "isDisjointFrom"
                | "isSubsetOf"
                | "isSupersetOf"
                | "symmetricDifference"
                | "union",
            ) => {
                return self.emit_set_algebra(method, &recv, args);
            }
            ("Int" | "Boolean", "hashCode") => return recv,
            ("Float", "hashCode") => {
                let value = self.bitcast_i64_to_double(&recv);
                let is_zero = self.emit_fcmp("oeq", &value, "0.0");
                let zero = self.is_nonzero(&is_zero);
                let hash = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{hash} = select i1 {zero}, i64 0, i64 {recv}"));
                return hash;
            }
            ("Int" | "Float", "compareTo") => {
                let rhs = self.std_word(args, 1, "0");
                let helper = if recv_kind == "Float" {
                    let rhs_kind = self.expression_value_kind(args[1]);
                    let rhs = self.std_to_double(&rhs, rhs_kind);
                    let lhs = self.bitcast_i64_to_double(&recv);
                    return self.emit_std_i64(
                        "@tsp_float_compare",
                        &[format!("double {lhs}"), format!("double {rhs}")],
                    );
                } else {
                    "@tsp_int_compare"
                };
                return self.emit_std_i64(helper, &[format!("i64 {recv}"), format!("i64 {rhs}")]);
            }
            ("String", "equals") => {
                let rhs = self.std_word(args, 1, "0");
                return self.emit_string_compare("==", &recv, &rhs);
            }
            ("String", "compareTo") => {
                let rhs = self.std_word(args, 1, "0");
                let lhs_ptr = self.inttoptr(&recv);
                let rhs_ptr = self.inttoptr(&rhs);
                let cmp = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{cmp} = call i32 @tsp_string_compare_utf16(ptr {lhs_ptr}, ptr {rhs_ptr})"
                ));
                let order = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{order} = add i32 {cmp}, 1"));
                let word = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{word} = zext i32 {order} to i64"));
                return word;
            }
            ("String", "hashCode") => {
                let ptr = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_string_hash", &[format!("ptr {ptr}")]);
            }
            ("String", "get") => {
                let index = self.std_word(args, 1, "0");
                return self.emit_index(args[0], &recv, &index);
            }
            ("String", "iterator") => {
                let class = self
                    .module
                    .classes
                    .iter()
                    .find(|class| class.name == "$StringIterator")
                    .expect("the String iterator class is registered before lowering");
                let class_id = class.class_id;
                let vtable = user_vtable_symbol(&class.name);
                let text = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_iterator_new",
                    &[
                        format!("ptr {text}"),
                        format!("i64 {class_id}"),
                        format!("ptr {vtable}"),
                    ],
                );
            }
            ("StringIterator", "next") => {
                return self.emit_std_i64("@tsp_string_iterator_next", &[format!("i64 {recv}")]);
            }
            ("String", "length") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_strlen", &[format!("ptr {p}")]);
            }
            ("String", "charAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_char_at2",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "charCodeAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_char_code_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "codePointAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_code_point_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "at") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "indexOf") | ("String", "lastIndexOf") => {
                let sub = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&sub);
                let p = self.inttoptr(&recv);
                let fname = if method == "indexOf" {
                    "@tsp_string_index_of"
                } else {
                    "@tsp_string_last_index_of"
                };
                let from = if args.len() >= 3 {
                    self.std_word(args, 2, "-1")
                } else if method == "lastIndexOf" {
                    "-1".to_owned()
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("i64 {from}"),
                    ],
                );
            }
            ("String", "includes") => {
                let sub = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&sub);
                let p = self.inttoptr(&recv);
                let from = self.std_word(args, 2, "0");
                return self.emit_std_i64(
                    "@tsp_string_includes",
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("i64 {from}"),
                    ],
                );
            }
            ("String", "startsWith") | ("String", "endsWith") => {
                let needle = self.std_word(args, 1, "0");
                let np = self.inttoptr(&needle);
                let p = self.inttoptr(&recv);
                let fname = if method == "startsWith" {
                    "@tsp_string_starts_with"
                } else {
                    "@tsp_string_ends_with"
                };
                let def = if method == "startsWith" {
                    "0"
                } else {
                    "9223372036854775807"
                };
                let pos = self.std_word(args, 2, def);
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("ptr {np}"),
                        format!("i64 {pos}"),
                    ],
                );
            }
            ("String", "slice") | ("String", "substring") => {
                let start = self.std_word(args, 1, "0");
                let end = self.std_word(args, 2, "9223372036854775807");
                let p = self.inttoptr(&recv);
                let fname = if method == "slice" {
                    "@tsp_string_slice"
                } else {
                    "@tsp_string_substring"
                };
                return self.emit_std_ptr(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
            }
            ("String", "toLowerCase") | ("String", "toUpperCase") => {
                let p = self.inttoptr(&recv);
                let upper = if method == "toUpperCase" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_case",
                    &[format!("ptr {p}"), format!("i64 {upper}")],
                );
            }
            ("String", "isWellFormed") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_string_is_well_formed", &[format!("ptr {p}")]);
            }
            ("String", "toWellFormed") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_string_to_well_formed", &[format!("ptr {p}")]);
            }
            ("String", "normalize") => {
                let p = self.inttoptr(&recv);
                let form = match args.get(1).copied() {
                    Some(arg)
                        if !matches!(
                            self.expression_value_kind(arg),
                            MirValueKind::Undefined | MirValueKind::Null
                        ) =>
                    {
                        let word = self.emit_expression(arg);
                        self.inttoptr(&word)
                    }
                    _ => "null".to_owned(),
                };
                return self.emit_std_ptr(
                    "@tsp_string_normalize",
                    &[format!("ptr {p}"), format!("ptr {form}")],
                );
            }
            ("String", "trim") | ("String", "trimStart") | ("String", "trimEnd") => {
                let p = self.inttoptr(&recv);
                let mode = match method {
                    "trimStart" => "1",
                    "trimEnd" => "2",
                    _ => "0",
                };
                return self.emit_std_ptr(
                    "@tsp_string_trim",
                    &[format!("ptr {p}"), format!("i64 {mode}")],
                );
            }
            ("String", "repeat") => {
                let count = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_repeat",
                    &[format!("ptr {p}"), format!("i64 {count}")],
                );
            }
            ("String", "padStart") | ("String", "padEnd") => {
                let target = self.std_word(args, 1, "0");
                let pad = if let Some(id) = args.get(2) {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    let s = if k == MirValueKind::String {
                        w
                    } else {
                        self.emit_to_string(&w, k)
                    };
                    let pp = self.inttoptr(&s);
                    format!("ptr {pp}")
                } else {
                    "ptr null".to_owned()
                };
                let p = self.inttoptr(&recv);
                let at_start = if method == "padStart" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_pad",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {target}"),
                        pad,
                        format!("i64 {at_start}"),
                    ],
                );
            }
            ("String", "split") => {
                let sep = if let Some(id) = args.get(1) {
                    let w = self.emit_expression(*id);
                    if self.expression_value_kind(*id) == MirValueKind::Undefined {
                        "ptr null".to_owned()
                    } else {
                        let pp = self.inttoptr(&w);
                        format!("ptr {pp}")
                    }
                } else {
                    "ptr null".to_owned()
                };
                let limit = self.std_word(args, 2, "-1");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_split",
                    &[format!("ptr {p}"), sep, format!("i64 {limit}")],
                );
            }
            ("String", "replace") | ("String", "replaceAll") => {
                let search = self.std_word(args, 1, "0");
                let repl = self.std_word(args, 2, "0");
                let sp = self.inttoptr(&search);
                let rp = self.inttoptr(&repl);
                let p = self.inttoptr(&recv);
                let all = if method == "replaceAll" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_replace",
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("ptr {rp}"),
                        format!("i64 {all}"),
                    ],
                );
            }
            ("String", "concat") => {
                let mut acc = recv;
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let s = if k == MirValueKind::String {
                        w
                    } else {
                        self.emit_value_to_string(&w, k)
                    };
                    acc = self.emit_string_concat(&acc, &s);
                }
                return acc;
            }
            ("String", "toString") | ("String", "valueOf") => return recv,
            ("Array", "push") => {
                let mut arr_ptr = self.inttoptr(&recv);
                for &arg in args.iter().skip(1) {
                    let v = self.emit_expression(arg);
                    let grown = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {v})"
                    ));
                    arr_ptr = grown;
                }
                let arr_word = self.ptrtoint(&arr_ptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &arr_word);
                }
                let len = self.load_i64(&arr_ptr);
                return len;
            }
            ("Array", "pop") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_array_pop", &[format!("ptr {p}")]);
            }
            ("Array", "shift") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_array_shift", &[format!("ptr {p}")]);
            }
            ("Array", "unshift") => {
                let mut arr_ptr = self.inttoptr(&recv);
                for &arg in args.iter().skip(1) {
                    let v = self.emit_expression(arg);
                    let grown = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown} = call ptr @tsp_array_unshift(ptr {arr_ptr}, i64 {v})"
                    ));
                    arr_ptr = grown;
                }
                let arr_word = self.ptrtoint(&arr_ptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &arr_word);
                }
                let len = self.load_i64(&arr_ptr);
                return len;
            }
            ("Array", "at") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self
                    .emit_std_i64("@tsp_array_at", &[format!("ptr {p}"), format!("i64 {idx}")]);
            }
            ("Array", "get") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_array_index",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("Array", "set") => {
                let idx = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let p = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_array_set",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {idx}"),
                        format!("i64 {val}"),
                    ],
                );
                return "0".to_owned();
            }
            ("Array", "indexOf") | ("Array", "lastIndexOf") | ("Array", "includes") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let p = self.inttoptr(&recv);
                let from = if args.len() >= 3 {
                    self.std_word(args, 2, "0")
                } else if method == "lastIndexOf" {
                    "-1".to_owned()
                } else {
                    "0".to_owned()
                };
                if method == "includes" {
                    return self.emit_std_i64(
                        "@tsp_array_includes",
                        &[
                            format!("ptr {p}"),
                            format!("i64 {val}"),
                            format!("i64 {from}"),
                            format!("i64 {kind}"),
                        ],
                    );
                }
                let last = if method == "lastIndexOf" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find_index",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {val}"),
                        format!("i64 {from}"),
                        format!("i64 {last}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Array", "findLast") | ("Array", "findLastIndex") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let want = if method == "findLastIndex" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find_last",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {want}"),
                    ],
                );
            }
            ("Array", "slice") => {
                let start = self.std_word(args, 1, "0");
                let end = self.std_word(args, 2, "9223372036854775807");
                return self.emit_std_array_slice(&recv, &start, &end);
            }
            ("Array", "concat") => {
                let p = self.inttoptr(&recv);
                let mut acc = self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")]);
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let accp = self.inttoptr(&acc);
                    if k == MirValueKind::Array {
                        let ap = self.inttoptr(&w);
                        let merged = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{merged} = call ptr @tsp_array_append_all(ptr {accp}, ptr {ap})"
                        ));
                        acc = self.ptrtoint(&merged);
                    } else {
                        let merged = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{merged} = call ptr @tsp_array_push(ptr {accp}, i64 {w})"
                        ));
                        acc = self.ptrtoint(&merged);
                    }
                }
                return acc;
            }
            ("Array", "join") => {
                let sep = if let Some(id) = args.get(1) {
                    let w = self.emit_expression(*id);
                    let pp = self.inttoptr(&w);
                    format!("ptr {pp}")
                } else {
                    "ptr null".to_owned()
                };
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_join", &[format!("ptr {p}"), sep]);
            }
            ("Array", "reverse") | ("Array", "toReversed") => {
                if method == "toReversed" {
                    let p = self.inttoptr(&recv);
                    let copy = self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")]);
                    let cp = self.inttoptr(&copy);
                    let rev = self.emit_std_ptr("@tsp_array_reverse", &[format!("ptr {cp}")]);
                    return rev;
                }
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_reverse", &[format!("ptr {p}")]);
            }
            ("Array", "fill") => {
                let val = self.std_word(args, 1, "0");
                let start = self.std_word(args, 2, "0");
                let end = self.std_word(args, 3, "9223372036854775807");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_fill",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {val}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
            }
            ("Array", "copyWithin") => {
                let target = self.std_word(args, 1, "0");
                let start = self.std_word(args, 2, "0");
                let end = self.std_word(args, 3, "9223372036854775807");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_copy_within",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {target}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
            }
            ("Array", "with") => {
                let idx = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_with",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {idx}"),
                        format!("i64 {val}"),
                    ],
                );
            }
            ("Array", "toSpliced") => {
                let start = self.std_word(args, 1, "0");
                let skip = if args.len() >= 3 {
                    self.std_word(args, 2, "4611686018427387904")
                } else {
                    "4611686018427387904".to_owned()
                };
                let mut items_ptr = "ptr null".to_owned();
                if args.len() > 3 {
                    let items_word = self.emit_array_literal(&args[3..]);
                    let ip = self.inttoptr(&items_word);
                    items_ptr = format!("ptr {ip}");
                }
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_to_spliced",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {start}"),
                        format!("i64 {skip}"),
                        items_ptr,
                    ],
                );
            }
            ("Array", "splice") => {
                let start = self.std_word(args, 1, "0");
                let del = if args.len() >= 3 {
                    self.std_word(args, 2, "4611686018427387904")
                } else {
                    "4611686018427387904".to_owned()
                };
                let mut items_ptr = "ptr null".to_owned();
                if args.len() > 3 {
                    let items_word = self.emit_array_literal(&args[3..]);
                    let ip = self.inttoptr(&items_word);
                    items_ptr = format!("ptr {ip}");
                }
                let p = self.inttoptr(&recv);
                let slot = self.fn_ctx.alloc_slot();
                let newptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{newptr} = call ptr @tsp_array_splice(ptr {p}, i64 {start}, i64 {del}, {items_ptr}, ptr {slot})"
                ));
                let newword = self.ptrtoint(&newptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &newword);
                }
                return self.load_i64(&slot);
            }
            ("Array", "toString") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_to_string", &[format!("ptr {p}")]);
            }
            ("Array", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_array_foreach",
                    &[format!("ptr {p}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Array", "map") | ("Array", "filter") | ("Array", "flatMap") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let fname = match method {
                    "map" => "@tsp_array_map",
                    "filter" => "@tsp_array_filter",
                    _ => "@tsp_array_flat_map",
                };
                return self.emit_std_ptr(fname, &[format!("ptr {p}"), format!("i64 {clos}")]);
            }
            ("Array", "reduce") | ("Array", "reduceRight") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let has_init = if args.len() >= 3 { "1" } else { "0" };
                let init = self.std_word(args, 2, "0");
                let right = if method == "reduceRight" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_reduce",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {init}"),
                        format!("i64 {has_init}"),
                        format!("i64 {right}"),
                    ],
                );
            }
            ("Array", "find") | ("Array", "findIndex") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let want = if method == "findIndex" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {want}"),
                    ],
                );
            }
            ("Array", "some") | ("Array", "every") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let we = if method == "every" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_some_every",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {we}"),
                    ],
                );
            }
            ("Array", "flat") => {
                let depth = self.std_word(args, 1, "1");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_flat",
                    &[format!("ptr {p}"), format!("i64 {depth}")],
                );
            }
            ("Array", "sort") | ("Array", "toSorted") => {
                let clos = self.std_word(args, 1, "0");
                let arr_word = if method == "toSorted" {
                    let p = self.inttoptr(&recv);
                    self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")])
                } else {
                    recv.clone()
                };
                let p = self.inttoptr(&arr_word);
                return self.emit_std_ptr(
                    "@tsp_array_sort",
                    &[format!("ptr {p}"), format!("i64 {clos}")],
                );
            }
            ("Int", "toString") => {
                let kind = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                if args.len() >= 2 {
                    let radix = self.std_word(args, 1, "10");
                    let v = if kind == MirValueKind::Float {
                        let d = self.bitcast_i64_to_double(&recv);
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{r} = fptosi double {d} to i64"));
                        r
                    } else {
                        recv.clone()
                    };
                    return self.emit_std_ptr(
                        "@tsp_int_to_base",
                        &[format!("i64 {v}"), format!("i64 {radix}")],
                    );
                }
                if kind == MirValueKind::Float {
                    let d = self.bitcast_i64_to_double(&recv);
                    return self
                        .emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")]);
                }
                return self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {recv}")]);
            }
            ("Int", "toInt") => return recv,
            ("Int", "toFloat") => {
                let d = self.sitofp_i64_to_double(&recv);
                return self.bitcast_double_to_i64(&d);
            }
            ("Int", "toInt8")
            | ("Int", "toInt16")
            | ("Int", "toInt32")
            | ("Int", "toUInt8")
            | ("Int", "toUInt16")
            | ("Int", "toUInt32")
            | ("Int", "toUInt64") => {
                let (min, max) = match method {
                    "toInt8" => (-128, 127),
                    "toInt16" => (-32768, 32767),
                    "toInt32" => (-2147483648, 2147483647),
                    "toUInt8" => (0, 255),
                    "toUInt16" => (0, 65535),
                    "toUInt32" => (0, 4294967295),
                    "toUInt64" => (0, i64::MAX),
                    _ => unreachable!(),
                };
                return self.emit_std_i64(
                    "@tsp_int_cast_checked",
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {min}"),
                        format!("i64 {max}"),
                    ],
                );
            }
            ("Float", "isFinite") => {
                return self.emit_std_i64("@tsp_double_is_finite", &[format!("i64 {recv}")]);
            }
            ("Float", "isNaN") => {
                return self.emit_std_i64("@tsp_is_nan", &[format!("i64 {recv}")]);
            }
            ("Float", "isInteger") => {
                return self.emit_std_i64("@tsp_double_is_integer", &[format!("i64 {recv}")]);
            }
            ("Float", "toInt") => {
                return self.emit_std_i64("@tsp_float_to_int_checked", &[format!("i64 {recv}")]);
            }
            ("Float", "toFloat") => return recv,
            ("Float", "toFloat32") => {
                let d = self.bitcast_i64_to_double(&recv);
                let f32_value = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{f32_value} = fptrunc double {d} to float"));
                let rounded = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{rounded} = fpext float {f32_value} to double"));
                return self.bitcast_double_to_i64(&rounded);
            }
            ("Float", "toFixed") | ("Float", "toPrecision") | ("Float", "toExponential") => {
                let digits = self.std_word(args, 1, "6");
                let helper = match method {
                    "toFixed" => "@tsp_double_to_fixed",
                    "toPrecision" => "@tsp_double_to_precision",
                    _ => "@tsp_double_to_exponential",
                };
                return self
                    .emit_std_ptr(helper, &[format!("i64 {recv}"), format!("i64 {digits}")]);
            }
            ("Float", "toString") => {
                if args.len() > 1 {
                    let integer =
                        self.emit_std_i64("@tsp_float_to_int_checked", &[format!("i64 {recv}")]);
                    let radix = self.std_word(args, 1, "10");
                    return self.emit_std_ptr(
                        "@tsp_int_to_base",
                        &[format!("i64 {integer}"), format!("i64 {radix}")],
                    );
                }
                let d = self.bitcast_i64_to_double(&recv);
                return self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")]);
            }
            ("Boolean", "toString") => {
                let t = self.is_nonzero(&recv);
                let p = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{p} = select i1 {t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                ));
                return self.ptrtoint(&p);
            }
            ("Boolean", "valueOf") => return recv,
            ("Symbol", "toString") => {
                return self.emit_std_ptr("@tsp_symbol_to_string", &[format!("i64 {recv}")]);
            }
            ("Symbol", "valueOf") => return recv,
            ("Symbol", "description") => {
                return self.emit_std_ptr("@tsp_symbol_desc", &[format!("i64 {recv}")]);
            }
            ("Error", "toString") => {
                return self.emit_std_ptr("@tsp_error_to_string", &[format!("i64 {recv}")]);
            }
            ("Error", "message") => {
                return self.emit_std_ptr("@tsp_error_message", &[format!("i64 {recv}")]);
            }
            ("Error", "name") => {
                return self.emit_std_ptr("@tsp_error_name", &[format!("i64 {recv}")]);
            }
            ("Error", "cause") => {
                return self.emit_std_i64("@tsp_error_cause", &[format!("i64 {recv}")]);
            }
            ("Error", "stack") => {
                return self.emit_std_i64("@tsp_error_stack", &[format!("i64 {recv}")]);
            }
            ("Map", "set") => {
                let key = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_set_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "get") | ("Map", "has") | ("Map", "delete") => {
                let key = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                let fname = match method {
                    "get" => "@tsp_map_get_h",
                    "has" => "@tsp_map_has_h",
                    _ => "@tsp_map_delete_h",
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "clear") => {
                let mp = self.inttoptr(&recv);
                self.emit_std_void("@tsp_map_clear", &[format!("ptr {mp}")]);
                return "0".to_owned();
            }
            ("Map", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let mp = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_map_foreach",
                    &[format!("ptr {mp}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Map", "size") => {
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_map_size", &[format!("ptr {mp}")]);
            }
            ("Set", "add") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let sp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_set_add_h",
                    &[
                        format!("ptr {sp}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Set", "has") | ("Set", "delete") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let sp = self.inttoptr(&recv);
                let fname = if method == "has" {
                    "@tsp_set_has_h"
                } else {
                    "@tsp_set_delete_h"
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {sp}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Set", "clear") => {
                let sp = self.inttoptr(&recv);
                self.emit_std_void("@tsp_set_clear", &[format!("ptr {sp}")]);
                return "0".to_owned();
            }
            ("Set", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_set_foreach",
                    &[format!("ptr {sp}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Set", "size") => {
                let sp = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_set_size", &[format!("ptr {sp}")]);
            }
            ("ArrayBuffer", "slice") => {
                let start = self.std_word(args, 1, "0");
                let end = self.std_word(args, 2, "9223372036854775807");
                return self.emit_std_i64(
                    "@tsp_ab_slice",
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
            }
            ("ArrayBuffer", "byteLength") => {
                return self.emit_std_i64("@tsp_ab_len", &[format!("i64 {recv}")]);
            }
            ("TypedArray", "length") => {
                return self.emit_std_i64("@tsp_ta_length", &[format!("i64 {recv}")]);
            }
            ("TypedArray", "byteLength") => {
                return self.emit_std_i64("@tsp_ta_byte_length", &[format!("i64 {recv}")]);
            }
            ("TypedArray", "byteOffset") => {
                return self.emit_std_i64("@tsp_ta_byte_offset", &[format!("i64 {recv}")]);
            }
            ("TypedArray", "buffer") => {
                return self.emit_std_i64("@tsp_ta_buffer", &[format!("i64 {recv}")]);
            }
            ("DataView", m) if m.starts_with("get") => {
                let off = self.std_word(args, 1, "0");
                let le = self.std_word(args, 2, "0");
                let suffix = match m {
                    "getInt8" => "i8",
                    "getUint8" => "u8",
                    "getInt16" => "i16",
                    "getUint16" => "u16",
                    "getInt32" => "i32",
                    "getUint32" => "u32",
                    "getFloat32" => "f32",
                    _ => "f64",
                };
                let fname = format!("@tsp_dv_get_{suffix}");
                return self.emit_std_i64(
                    &fname,
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {off}"),
                        format!("i64 {le}"),
                    ],
                );
            }
            ("DataView", m) if m.starts_with("set") => {
                let off = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let le = self.std_word(args, 3, "0");
                let suffix = match m {
                    "setInt8" => "i8",
                    "setUint8" => "u8",
                    "setInt16" => "i16",
                    "setUint16" => "u16",
                    "setInt32" => "i32",
                    "setUint32" => "u32",
                    "setFloat32" => "f32",
                    _ => "f64",
                };
                let fname = format!("@tsp_dv_set_{suffix}");
                self.emit_std_void(
                    &fname,
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {off}"),
                        format!("i64 {val}"),
                        format!("i64 {le}"),
                    ],
                );
                return val;
            }
            ("DataView", "byteLength") | ("DataView", "byteOffset") | ("DataView", "buffer") => {
                let p = self.inttoptr(&recv);
                let offset = match method {
                    "buffer" => 0,
                    "byteOffset" => 1,
                    _ => 2,
                };
                let slot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot} = getelementptr inbounds i64, ptr {p}, i64 {offset}"
                ));
                return self.load_i64(&slot);
            }
            _ => {}
        }
        self.unsupported(format!("标准库调用 `{recv_kind}.{method}`"));
        "0".to_owned()
    }

    fn emit_direct_call(&mut self, name: &str, args: &[mir::MirExprId]) -> String {
        let hidden = self
            .module
            .function_type_params
            .get(name)
            .map(|params| vec!["0".to_owned(); params.len()])
            .unwrap_or_default();
        self.emit_direct_call_with_extra(name, args, hidden)
    }

    fn emit_direct_call_with_extra(
        &mut self,
        name: &str,
        args: &[mir::MirExprId],
        extra: Vec<String>,
    ) -> String {
        let expected_params = self.module.function_param_kinds.get(name).cloned();
        let param_count = self.module.function_param_counts.get(name).copied();
        let has_rest = self
            .module
            .function_has_rest
            .get(name)
            .copied()
            .unwrap_or(false);

        let fixed_count = if has_rest {
            param_count.unwrap_or(args.len()).saturating_sub(1)
        } else {
            param_count.unwrap_or(args.len())
        };

        let mut evaluated_args = Vec::with_capacity(fixed_count);
        for index in 0..fixed_count {
            if let Some(&argument) = args.get(index) {
                let raw = self.emit_expression(argument);
                let expect_float = expected_params
                    .as_ref()
                    .and_then(|kinds| kinds.get(index))
                    .copied()
                    == Some(MirValueKind::Float);
                let arg_is_float = self.expression_value_kind(argument) == MirValueKind::Float;
                let final_arg = if expect_float && !arg_is_float {
                    let f = self.sitofp_i64_to_double(&raw);
                    self.bitcast_double_to_i64(&f)
                } else {
                    raw
                };
                evaluated_args.push(final_arg);
            } else {
                evaluated_args.push("0".to_owned());
            }
        }
        // Extra arguments beyond the declared parameters are still evaluated
        // left-to-right for their side effects, then discarded.
        for &argument in args.iter().skip(fixed_count) {
            let _ = self.emit_expression(argument);
        }
        if has_rest {
            let rest_slice = if args.len() > fixed_count {
                &args[fixed_count..]
            } else {
                &[]
            };
            let rest_arr = self.emit_array_literal(rest_slice);
            evaluated_args.push(rest_arr);
        }

        let mut call_parts = vec!["ptr null".to_owned()];
        for val in &evaluated_args {
            call_parts.push(format!("i64 {val}"));
        }
        for val in &extra {
            call_parts.push(format!("i64 {val}"));
        }
        let sym = user_fn_symbol(name);
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {sym}({})",
            call_parts.join(", ")
        ));
        res
    }

    fn emit_spread_call(&mut self, callee: mir::MirExprId, args: &[MirCallArg]) -> String {
        let clos_word = match self.module.expression(callee).clone() {
            MirExpression::Local { name } => self.load_var_or_fn(&name),
            _ => self.emit_expression(callee),
        };
        self.emit_closure_call_with_args(&clos_word, args, None)
    }

    fn emit_closure_call_with_args(
        &mut self,
        clos_word: &str,
        args: &[MirCallArg],
        param_hint_fn: Option<&str>,
    ) -> String {
        let expected_params =
            param_hint_fn.and_then(|name| self.module.function_param_kinds.get(name).cloned());
        let clos_ptr = self.inttoptr(clos_word);
        let thunk_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{thunk_ptr} = load ptr, ptr {clos_ptr}"));

        let has_spread = args.iter().any(|a| matches!(a, MirCallArg::Spread(_)));
        if has_spread {
            let segments: Vec<MirArraySegment> = args
                .iter()
                .map(|a| match a {
                    MirCallArg::Value(e) => MirArraySegment::Value(*e),
                    MirCallArg::Spread(e) => MirArraySegment::Spread(*e),
                })
                .collect();
            let arr_word = self.emit_array_concat(&segments);
            let arr_ptr = self.inttoptr(&arr_word);
            let argc = self.load_i64(&arr_ptr);
            let argv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
            ));
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 {argc}, ptr {argv})"
            ));
            return res;
        }

        if args.is_empty() {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 0, ptr null)"
            ));
            return res;
        }

        // Evaluate all arguments before writing to `%call_argv` so nested
        // indirect calls cannot clobber the argument buffer.
        let mut vals = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let MirCallArg::Value(expr) = arg else {
                unreachable!()
            };
            let raw = self.emit_expression(*expr);
            let expect_float = expected_params
                .as_ref()
                .and_then(|kinds| kinds.get(index))
                .copied()
                == Some(MirValueKind::Float);
            let arg_is_float = self.expression_value_kind(*expr) == MirValueKind::Float;
            let final_arg = if expect_float && !arg_is_float {
                let f = self.sitofp_i64_to_double(&raw);
                self.bitcast_double_to_i64(&f)
            } else {
                raw
            };
            vals.push(final_arg);
        }

        self.fn_ctx.max_indirect_argc = self.fn_ctx.max_indirect_argc.max(vals.len());
        for (index, val) in vals.iter().enumerate() {
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr %call_argv, i64 {index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot}"));
        }
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 {}, ptr %call_argv)",
            vals.len()
        ));
        res
    }

    fn emit_value_to_string(&mut self, val: &str, kind: MirValueKind) -> String {
        match kind {
            MirValueKind::String => val.to_owned(),
            MirValueKind::Unknown => {
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{ptr} = call ptr @tsp_render_unknown(i64 {val})"));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Float => {
                let f = self.bitcast_i64_to_double(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_float_to_string_heap(double {f})"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Int => {
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_int_to_string_heap(i64 {val})"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Boolean => {
                let is_true = self.is_nonzero(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_true}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Null => {
                let is_zero = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_zero} = icmp eq i64 {val}, 0"));
                let as_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_zero}, ptr @.tsp_null_str, ptr {as_ptr}"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Undefined => {
                let is_zero = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_zero} = icmp eq i64 {val}, 0"));
                let as_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_zero}, ptr @.tsp_undefined_str, ptr {as_ptr}"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Array => {
                let arr_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_array_to_string(ptr {arr_ptr})"
                ));
                self.ptrtoint(&ptr)
            }
        }
    }

    fn emit_to_string(&mut self, val: &str, kind: MirValueKind) -> String {
        match kind {
            MirValueKind::Unknown => self.emit_value_to_string(val, MirValueKind::Int),
            other => self.emit_value_to_string(val, other),
        }
    }

    fn emit_console_log_call(&mut self, args: &[mir::MirExprId]) {
        if args.is_empty() {
            self.fn_ctx
                .push_inst("call void @tsp_console_log(ptr @.tsp_empty_str)");
            return;
        }
        let mut acc = String::new();
        for (index, argument) in args.iter().enumerate() {
            let val = self.emit_expression(*argument);
            let kind = self.expression_value_kind(*argument);
            let rendered = self.emit_value_to_string(&val, kind);
            if index == 0 {
                acc = rendered;
            } else {
                let space_word = self.ptrtoint("@.tsp_space_str");
                let spaced = self.emit_string_concat(&acc, &space_word);
                acc = self.emit_string_concat(&spaced, &rendered);
            }
        }
        let acc_ptr = self.inttoptr(&acc);
        self.fn_ctx
            .push_inst(&format!("call void @tsp_console_log(ptr {acc_ptr})"));
    }

    fn emit_string_concat(&mut self, left: &str, right: &str) -> String {
        let left_ptr = self.inttoptr(left);
        let right_ptr = self.inttoptr(right);
        let res_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res_ptr} = call ptr @tsp_string_concat(ptr {left_ptr}, ptr {right_ptr})"
        ));
        self.ptrtoint(&res_ptr)
    }

    fn emit_array_set(&mut self, arr_word: &str, idx_val: &str, val: &str) {
        let arr_ptr = self.inttoptr(arr_word);
        self.fn_ctx.push_inst(&format!(
            "call void @tsp_array_set(ptr {arr_ptr}, i64 {idx_val}, i64 {val})"
        ));
    }

    fn emit_template_concat(&mut self, quasis: &[String], parts: &[mir::MirExprId]) -> String {
        if quasis.len() != parts.len() + 1 {
            self.unsupported("模板字面量的结构");
            return "0".to_owned();
        }
        let mut acc = self.ptrtoint("@.tsp_empty_str");
        for (index, quasi) in quasis.iter().enumerate() {
            if !quasi.is_empty() {
                let sym = self.strings.intern(quasi);
                let quasi_word = self.ptrtoint(&sym);
                acc = self.emit_string_concat(&acc, &quasi_word);
            }
            if let Some(part) = parts.get(index) {
                let part_val = self.emit_expression(*part);
                let kind = self.expression_value_kind(*part);
                let rendered = match kind {
                    MirValueKind::Unknown => {
                        self.emit_value_to_string(&part_val, MirValueKind::Int)
                    }
                    other => self.emit_value_to_string(&part_val, other),
                };
                acc = self.emit_string_concat(&acc, &rendered);
            }
        }
        acc
    }

    fn expression_value_kind(&self, id: mir::MirExprId) -> MirValueKind {
        self.module
            .expression_value_kinds
            .get(id.index())
            .copied()
            .unwrap_or(MirValueKind::Unknown)
    }

    fn is_optional_string_code_point(&self, id: mir::MirExprId) -> bool {
        let (MirExpression::Call { callee, .. }
        | MirExpression::SpreadCall { callee, .. }
        | MirExpression::OptionalCall { callee, .. }) = self.module.expression(id)
        else {
            return false;
        };
        matches!(
            self.module.expression(*callee),
            MirExpression::Local { name }
                if matches!(
                    name.as_str(),
                    "$std:String_charCodeAt" | "$std:String_codePointAt"
                )
        )
    }

    fn emit_optional_undefined_compare(&mut self, value: &str, op: &str) -> String {
        let is_zero = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_zero} = icmp eq i64 {value}, 0"));
        let undefined = self.ptrtoint("@.tsp_undefined_str");
        let is_sentinel = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_sentinel} = icmp eq i64 {value}, {undefined}"));
        let matches_undefined = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{matches_undefined} = or i1 {is_zero}, {is_sentinel}"
        ));
        let equal = self.zext_i1_to_i64(&matches_undefined);
        if matches!(op, "==" | "===") {
            equal
        } else {
            let result = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{result} = xor i64 {equal}, 1"));
            result
        }
    }

    fn binary_add_is_string(&self, left: mir::MirExprId, right: mir::MirExprId) -> bool {
        self.expression_value_kind(left) == MirValueKind::String
            || self.expression_value_kind(right) == MirValueKind::String
    }

    fn load_var(&mut self, name: &str) -> String {
        if let Some(offset) = self.fn_ctx.gen_fields.get(name).copied() {
            let obj_word = self.load_var("$gen_self");
            let obj_ptr = self.inttoptr(&obj_word);
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            return self.load_i64(&slot_ptr);
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            return self.load_i64(&sym);
        }
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.load_i64(&cell)
        } else {
            self.load_i64(&ptr_name)
        }
    }

    fn load_var_or_fn(&mut self, name: &str) -> String {
        if self.fn_ctx.gen_fields.contains_key(name) {
            return self.load_var(name);
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            return self.load_i64(&sym);
        }
        if !self.fn_ctx.has_local(name) && self.declared_functions.contains(name) {
            let clos_sym = user_closure_symbol(name);
            return self.ptrtoint(&clos_sym);
        }
        self.load_var(name)
    }

    fn store_var(&mut self, name: &str, val: &str) {
        if let Some(offset) = self.fn_ctx.gen_fields.get(name).copied() {
            let obj_word = self.load_var("$gen_self");
            let obj_ptr = self.inttoptr(&obj_word);
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
            return;
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {sym}"));
            return;
        }
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {cell}"));
        } else {
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {ptr_name}"));
        }
    }

    /// Loads the heap cell pointer (`ptrtoint` as `i64`) of a boxed local to
    /// place into a newly allocated closure's environment.
    fn load_var_cell_word(&mut self, name: &str) -> String {
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.ptrtoint(&cell)
        } else {
            // Defensive fallback: allocate a one-off cell with the current value.
            let val = self.load_i64(&ptr_name);
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = call ptr @tsp_alloc(i64 8)"));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {cell}"));
            self.ptrtoint(&cell)
        }
    }

    fn load_i64(&mut self, ptr: &str) -> String {
        let reg = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{reg} = load i64, ptr {ptr}"));
        reg
    }

    fn load_ptr(&mut self, ptr: &str) -> String {
        let reg = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{reg} = load ptr, ptr {ptr}"));
        reg
    }

    fn is_nonzero(&mut self, val: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = icmp ne i64 {val}, 0"));
        cmp
    }

    fn zext_i1_to_i64(&mut self, cond: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = zext i1 {cond} to i64"));
        res
    }

    fn inttoptr(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = inttoptr i64 {val} to ptr"));
        res
    }

    fn ptrtoint(&mut self, ptr: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = ptrtoint ptr {ptr} to i64"));
        res
    }

    fn bitcast_i64_to_double(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = bitcast i64 {val} to double"));
        res
    }

    fn bitcast_double_to_i64(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = bitcast double {val} to i64"));
        res
    }

    fn sitofp_i64_to_double(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = sitofp i64 {val} to double"));
        res
    }
}
