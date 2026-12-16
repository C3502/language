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
//! - integers and `BigInt` values are unboxed signed `i64`;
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
#[derive(Debug, Clone, Default)]
pub struct EmitOptions {}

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
            (tsp::expand_path(path)?, true)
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
        let loaded = crate::modules::load_module_graph(path, source_file)?;
        return emit_loaded_modules(&loaded, _options);
    }
    emit_source_file(&source_file, _options)
}

/// Emits portable LLVM IR for a file-backed project entry.
pub fn emit_project(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
) -> Result<String, Vec<Diagnostic>> {
    let source_path = normalise_and_resolve(root.as_ref(), entry.as_ref(), entry.as_ref())?;
    let source = read_source_file(&source_path)?;
    emit_module(&source, &source_path)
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
    let lower = mir::lower(source_file, &mir::LowerOptions::default());
    emit_lower_result(lower)
}

fn emit_loaded_modules(
    modules: &[crate::modules::LoadedModule],
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let lower = mir::lower_modules(modules, &mir::LowerOptions::default());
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
        if self.entries.is_empty() {
            return;
        }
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
                out.push_str(&format!("  %pcell_{index} = call ptr @malloc(i64 8)\n"));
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
                out.push_str(&format!("  %lcell_{index} = call ptr @malloc(i64 8)\n"));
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
        out.push_str(crate::runtime::runtime_helpers());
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
        if self.module.classes.is_empty() {
            return;
        }
        out.push_str("; Class vtables and hierarchy table\n");
        let mut parents = vec![0i64; self.module.classes.len() + 1];
        for cls in &self.module.classes {
            if (cls.class_id as usize) < parents.len() {
                parents[cls.class_id as usize] = cls.parent_id;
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
        let table_len = parents.len();
        out.push_str(&format!(
            "@.tsp_class_parents = private constant [{table_len} x i64] [ {parent_entries} ]\n\n"
        ));
        out.push_str(&format!(
            "define internal i64 @tsp_instanceof(i64 %obj_word, i64 %target_id) {{\n\
entry:\n\
  %is_null = icmp eq i64 %obj_word, 0\n\
  br i1 %is_null, label %ret_false, label %read_cid\n\
read_cid:\n\
  %obj_ptr = inttoptr i64 %obj_word to ptr\n\
  %init_cid = load i64, ptr %obj_ptr\n\
  br label %loop\n\
loop:\n\
  %cid = phi i64 [ %init_cid, %read_cid ], [ %parent_cid, %next ]\n\
  %valid = icmp sgt i64 %cid, 0\n\
  %in_bounds = icmp slt i64 %cid, {table_len}\n\
  %ok = and i1 %valid, %in_bounds\n\
  br i1 %ok, label %check, label %ret_false\n\
check:\n\
  %eq = icmp eq i64 %cid, %target_id\n\
  br i1 %eq, label %ret_true, label %next\n\
next:\n\
  %p_slot = getelementptr inbounds i64, ptr @.tsp_class_parents, i64 %cid\n\
  %parent_cid = load i64, ptr %p_slot\n\
  br label %loop\n\
ret_true:\n\
  ret i64 1\n\
ret_false:\n\
  ret i64 0\n\
}}\n\n"
        ));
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
        self.loop_labels.clear();
        self.match_contexts.clear();
        self.in_async_fn = function.is_async;
        self.reject_targets.clear();
        self.finally_stack.clear();
        for parameter in &function.parameters {
            self.fn_ctx.declare_param(parameter);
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
        for index in 0..function.parameters.len() {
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
                if op == "+" && self.binary_add_is_string(left, right) {
                    self.emit_string_concat(&left_val, &right_val)
                } else if matches!(
                    op.as_str(),
                    "==" | "===" | "!=" | "!==" | "<" | "<=" | ">" | ">="
                ) && self.expression_value_kind(left) == MirValueKind::String
                    && self.expression_value_kind(right) == MirValueKind::String
                {
                    self.emit_string_compare(&op, &left_val, &right_val)
                } else if self.expression_value_kind(left) == MirValueKind::Float
                    || self.expression_value_kind(right) == MirValueKind::Float
                {
                    let left_is_float = self.expression_value_kind(left) == MirValueKind::Float;
                    let right_is_float = self.expression_value_kind(right) == MirValueKind::Float;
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
                let inst = if op == "++" { "add" } else { "sub" };
                let updated = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{updated} = {inst} i64 {old}, 1"));
                self.store_var(&name, &updated);
                if prefix {
                    updated
                } else {
                    old
                }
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
                    MirSpecialTest::IsInfinity => "@tsp_is_inf",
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
            } => self.emit_new_object(class_id, &class_name, field_count, &ctor_fn, &args),
            MirExpression::VirtualCall {
                object,
                vtable_slot,
                args,
            } => self.emit_virtual_call(object, vtable_slot, &args),
            MirExpression::InstanceOf {
                value,
                target_class_id,
            } => {
                let val = self.emit_expression(value);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_instanceof(i64 {val}, i64 {target_class_id})"
                ));
                res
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
            MirLiteral::Number(value) => match as_integer(*value) {
                Some(integer) => integer.to_string(),
                None => (value.to_bits() as i64).to_string(),
            },
            MirLiteral::Float(value) => (value.to_bits() as i64).to_string(),
            MirLiteral::Boolean(value) => if *value { "1" } else { "0" }.to_owned(),
            MirLiteral::String(value) => {
                let sym = self.strings.intern(value);
                self.ptrtoint(&sym)
            }
            MirLiteral::Null | MirLiteral::Undefined => "0".to_owned(),
            MirLiteral::BigInt(raw) => parse_bigint_literal(raw).unwrap_or(0).to_string(),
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
                let target_is_float =
                    self.module.value_kinds.get(target).copied() == Some(MirValueKind::Float);
                let value_is_float = self.expression_value_kind(value) == MirValueKind::Float;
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
            "+" => self.emit_simple_binop("add", left, right),
            "-" => self.emit_simple_binop("sub", left, right),
            "*" => self.emit_simple_binop("mul", left, right),
            "/" => self.emit_simple_binop("sdiv", left, right),
            "%" => self.emit_simple_binop("srem", left, right),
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
                    "{res} = call i64 @tsp_pow(i64 {left}, i64 {right})"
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
        self.fn_ctx.push_inst(&format!(
            "{cmp_i32} = call i32 @strcmp(ptr {left_ptr}, ptr {right_ptr})"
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
                self.fn_ctx.push_inst(&format!("{res} = sub i64 0, {val}"));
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
        self.unsupported(format!("成员 `{property}`（目前只支持 `.length`）"));
        "0".to_owned()
    }

    fn emit_index(&mut self, object: mir::MirExprId, obj_val: &str, idx_val: &str) -> String {
        let obj_ptr = self.inttoptr(obj_val);
        if self.expression_value_kind(object) == MirValueKind::String {
            let res_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res_ptr} = call ptr @tsp_string_char_at(ptr {obj_ptr}, i64 {idx_val})"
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
            .push_inst(&format!("{arr_ptr} = call ptr @malloc(i64 {bytes})"));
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

    fn emit_tagged_enum(&mut self, tag: i64, fields: &[mir::MirExprId]) -> String {
        let bytes = 8 + fields.len() * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @malloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {tag}, ptr {obj_ptr}"));
        for (index, field) in fields.iter().enumerate() {
            let val = self.emit_expression(*field);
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

    fn emit_new_object(
        &mut self,
        class_id: i64,
        class_name: &str,
        field_count: usize,
        ctor_fn: &str,
        args: &[MirCallArg],
    ) -> String {
        let bytes = (2 + field_count) * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @malloc(i64 {bytes})"));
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
        let obj_ptr = self.inttoptr(&obj_word);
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
        self.emit_thunk_call_with_receiver(&thunk_ptr, &obj_word, args)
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
            .push_inst(&format!("{clos_ptr} = call ptr @malloc(i64 {bytes})"));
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
                self.unsupported("只支持 `Console.log` 和 `Number.toString` 调用");
                "0".to_owned()
            }
            MirExpression::Local { name } => {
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

    fn emit_direct_call(&mut self, name: &str, args: &[mir::MirExprId]) -> String {
        let expected_params = self.module.function_param_kinds.get(name).cloned();
        let param_count = self.module.function_param_counts.get(name).copied();
        let has_rest = self
            .module
            .function_has_rest
            .get(name)
            .copied()
            .unwrap_or(false);

        if let Some(param_count) = param_count {
            if !has_rest && args.len() > param_count {
                self.unsupported("实参多于形参的调用");
                return "0".to_owned();
            }
        }

        let fixed_count = if has_rest {
            param_count.unwrap_or(args.len()).saturating_sub(1)
        } else {
            param_count.unwrap_or(args.len())
        };

        let mut evaluated_args = Vec::with_capacity(param_count.unwrap_or(args.len()));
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
            MirValueKind::String | MirValueKind::Unknown => val.to_owned(),
            MirValueKind::Float => {
                let f = self.bitcast_i64_to_double(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_float_to_string_heap(double {f})"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Number | MirValueKind::BigInt => {
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_number_to_string_heap(i64 {val})"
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
                self.unsupported("把数组渲染成字符串");
                "0".to_owned()
            }
        }
    }

    fn emit_to_string(&mut self, val: &str, kind: MirValueKind) -> String {
        match kind {
            MirValueKind::Unknown => self.emit_value_to_string(val, MirValueKind::Number),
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
                    MirValueKind::Array => {
                        self.unsupported("模板字面量中的数组插值");
                        self.ptrtoint("@.tsp_empty_str")
                    }
                    MirValueKind::Unknown => {
                        self.emit_value_to_string(&part_val, MirValueKind::Number)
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

    fn binary_add_is_string(&self, left: mir::MirExprId, right: mir::MirExprId) -> bool {
        self.expression_value_kind(left) == MirValueKind::String
            || self.expression_value_kind(right) == MirValueKind::String
    }

    fn load_var(&mut self, name: &str) -> String {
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
                .push_inst(&format!("{cell} = call ptr @malloc(i64 8)"));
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

/// Parses a numeric literal into the integer representation the backend uses.
fn as_integer(value: f64) -> Option<i64> {
    if value.fract() != 0.0 || value.is_nan() || value.is_infinite() {
        return None;
    }
    Some(value as i64)
}

/// Parses a BigInt literal text (`123n`, `0xffn`, `-42n`, etc.) into a 64-bit integer.
fn parse_bigint_literal(raw: &str) -> Option<i64> {
    let cleaned = raw.trim_end_matches(['n', 'N']).replace('_', "");
    if let Some(hex) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16).ok().map(|v| v as i64);
    }
    if let Some(bin) = cleaned
        .strip_prefix("0b")
        .or_else(|| cleaned.strip_prefix("0B"))
    {
        return u64::from_str_radix(bin, 2).ok().map(|v| v as i64);
    }
    if let Some(oct) = cleaned
        .strip_prefix("0o")
        .or_else(|| cleaned.strip_prefix("0O"))
    {
        return u64::from_str_radix(oct, 8).ok().map(|v| v as i64);
    }
    let (negative, digits) = if let Some(rest) = cleaned.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = cleaned.strip_prefix('+') {
        (false, rest)
    } else {
        (false, cleaned.as_str())
    };
    match digits.parse::<i64>() {
        Ok(v) => Some(if negative {
            v.checked_neg().unwrap_or(v)
        } else {
            v
        }),
        Err(_) => digits.parse::<u64>().ok().map(|v| v as i64),
    }
}
