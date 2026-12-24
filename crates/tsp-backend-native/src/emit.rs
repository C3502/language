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

mod codegen;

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

/// Emits a native project from modules that were already macro-expanded by
/// the frontend check pipeline.
///
/// Unlike [`emit_project_with_options`], this entry point never re-parses the
/// project or re-executes compile-time macros, so each macro invocation runs
/// at most once for a whole build.
pub fn emit_expanded_project_with_options(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    expanded: &tsp::ExpandedProject,
    options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let source_path = normalise_and_resolve(root.as_ref(), entry.as_ref(), entry.as_ref())?;
    let source_file = expanded.get(&source_path).cloned().ok_or_else(|| {
        vec![Diagnostic::error_with_code(
            Span::empty(0),
            "project-load",
            format!(
                "module `{}` was not expanded by the frontend check pipeline",
                source_path.display()
            ),
        )]
    })?;
    if crate::modules::has_relative_runtime_imports(&source_file) {
        let loaded = crate::modules::load_module_graph_from_expansion(
            &source_path,
            source_file,
            expanded,
            options.target,
        )?;
        return emit_loaded_modules(&loaded, options);
    }
    emit_source_file(&source_file, options)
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
    declared_functions: BTreeSet<String>,
    diagnostics: Vec<Diagnostic>,
    fn_ctx: FunctionBuilder,
    loop_labels: Vec<LoopLabels>,
    match_contexts: Vec<MatchContext>,
    in_async_fn: bool,
    reject_targets: Vec<String>,
    finally_stack: Vec<Vec<MirStatement>>,
}
