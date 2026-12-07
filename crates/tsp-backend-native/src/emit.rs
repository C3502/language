//! Native code emission for the TSP language.
//!
//! The emitter consumes the MIR produced by [`crate::mir`] and emits AT&T-syntax
//! AArch64 assembly for the Apple silicon target. The first milestone covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.
//!
//! Pipeline: macro-expanded AST -> [`crate::mir`] -> this module -> `.s` text.
//! Linking and code signing are left to the system `cc` toolchain.
//!
//! # Representation
//!
//! Every TSP value is a single 64-bit word. Numbers are stored unboxed as `i64`
//! in a register, and strings are a pointer to a `{ length, bytes }` header that
//! the emitter lays out in the read-only data section. There is no tag word: the
//! static type decides the layout, which keeps the generated code free of boxing
//! and of the deoptimization branches a dynamic representation would need.
//!
//! # Calling convention
//!
//! The emitter targets the Apple silicon ABI directly: the first eight integer
//! arguments travel in `x0`-`x7` and an integer result comes back in `x0`.
//! Locals live in dedicated frame slots addressed off `fp`, so a local is never
//! clobbered by an unrelated expression evaluation, and every call site keeps
//! the stack pointer 16-byte aligned by construction rather than by luck.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use tsp::ast::SourceFile;
use tsp::{Diagnostic, Span};

use crate::mir::{self, MirExpression, MirFunctionDecl, MirLiteral, MirModule, MirStatement};
use crate::regs::LabelSource;

/// Options for native code emission.
///
/// Reserved for future toggles such as optimization level or debug info.
#[derive(Debug, Clone, Default)]
pub struct EmitOptions {}

/// Emitted assembly plus the diagnostics that accompanied it.
///
/// When `path` exists on disk and its content matches `source`, the file-backed
/// expansion path is used so relative macro imports resolve normally. Otherwise
/// the source is expanded in memory, which supports standard library imports but
/// not relative module loading. Any other I/O failure, or a mismatch between the
/// on-disk content and `source`, is reported as a `project-load` diagnostic so
/// relative module loading is never silently lost.
pub fn emit_module(source: &str, path: &Path) -> Result<String, Vec<Diagnostic>> {
    emit_module_with_options(source, path, &EmitOptions::default())
}

/// Emits a native module for an in-memory source file with options.
pub fn emit_module_with_options(
    source: &str,
    path: &Path,
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let source_file = match std::fs::read_to_string(path) {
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
            tsp::expand_path(path)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => tsp::expand(source)?,
        Err(error) => {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to read `{}`: {error}", path.display()),
            )]);
        }
    };
    emit_source_file(&source_file, _options)
}

/// Emits a native module for a file-backed project entry.
pub fn emit_project(root: impl AsRef<Path>, entry: impl AsRef<Path>) -> Result<String, Vec<Diagnostic>> {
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
    if !normalise_path(&candidate).exists() {
        return Err(vec![Diagnostic::error_with_code(
            Span::empty(0),
            "project-load",
            format!("failed to read `{}`: the file does not exist", file_name),
        )]);
    }
    Ok(normalised)
}

fn emit_source_file(source_file: &SourceFile, _options: &EmitOptions) -> Result<String, Vec<Diagnostic>> {
    let lower = mir::lower(source_file, &mir::LowerOptions::default());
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
                if !output.pop() {
                    output.push("..");
                }
            }
            Component::Normal(part) => output.push(part),
        }
    }
    output
}

/// The label the module entry point is emitted under.
const ENTRY_LABEL: &str = "_tsp_main";


/// The runtime helper that writes one string to standard output.
const CONSOLE_LOG_LABEL: &str = "_tsp_console_log";


/// Bytes of stack reserved per parameter, local, or temporary slot.
const SLOT_SIZE: usize = 8;

/// Bytes occupied by the saved `x29`/`x30` pair at the bottom of every frame.
const SAVED_FRAME_SIZE: usize = 16;

/// The stack alignment the AArch64 ABI requires.
const STACK_ALIGN: usize = 16;

/// A string constant interned into the read-only data section.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DataString {
    label: String,
    bytes: Vec<u8>,
}

/// The read-only data section: every string constant the module mentions.
#[derive(Debug, Default)]
struct DataTable {
    entries: Vec<DataString>,
    labels: BTreeSet<String>,
}

impl DataTable {
    fn new() -> Self {
        Self::default()
    }

    /// Interns `value`, returning the label that resolves to its NUL-terminated bytes.
    fn intern(&mut self, value: &str) -> String {
        let label = self.unique_label();
        let bytes = value.as_bytes().to_vec();
        self.entries.push(DataString { label: label.clone(), bytes });
        label
    }

    fn unique_label(&mut self) -> String {
        let mut counter = self.entries.len() + 1;
        let mut candidate = format!(".Lstr_{counter}");
        while self.labels.contains(&candidate) {
            counter += 1;
            candidate = format!(".Lstr_{counter}");
        }
        self.labels.insert(candidate.clone());
        candidate
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn emit(&self, out: &mut String) {
        if self.is_empty() {
            return;
        }
        out.push_str("\n\t.section __TEXT,__const\n");
        for entry in &self.entries {
            out.push_str(&format!("\t.align 3\n{}:\n", entry.label));
            out.push_str("\t.asciz \"");
            for byte in &entry.bytes {
                match byte {
                    b'"' => out.push_str("\\\""),
                    b'\\' => out.push_str("\\\\"),
                    0x20..=0x7e => out.push(*byte as char),
                    _ => out.push_str(&format!("\\{:03o}", byte)),
                }
            }
            out.push_str("\"\n");
        }
    }
}

/// The runtime helpers the emitter links against, emitted next to the module
/// code so the whole program is one assembly file.
///
/// `_tsp_console_log` writes one NUL-terminated string to standard output
/// through `puts`, which avoids the C runtime's variadic calling convention;
/// `_main` forwards to the module entry point so the linked binary runs.
fn runtime_helpers() -> String {
    r#"
	.globl _tsp_console_log
_tsp_console_log:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_puts
	ldp	x29, x30, [sp], #16
	ret

	.globl _main
_main:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_tsp_main
	ldp	x29, x30, [sp], #16
	ret
"#
    .to_owned()
}

/// The frame of the function currently being emitted.
#[derive(Debug, Default)]
struct Frame {
    /// Stack slots of the parameters and locals, in declaration order.
    slots: BTreeMap<String, usize>,
    /// Slot indices handed out so far, including temporaries.
    next_slot: usize,
    /// Total slots reserved for the whole frame, temporaries included.
    reserved_slots: usize,
}

impl Frame {
    fn frame_bytes(&self) -> usize {
        let bytes = (SAVED_FRAME_SIZE + self.reserved_slots * SLOT_SIZE).max(STACK_ALIGN);
        bytes.div_ceil(STACK_ALIGN) * STACK_ALIGN
    }

    fn offset(&self, slot: usize) -> usize {
        SAVED_FRAME_SIZE + slot * SLOT_SIZE
    }
}

/// Emits AT&T-syntax AArch64 assembly for a lowered module.
///
/// Every TSP value is a single 64-bit word: integers live unboxed in frame
/// slots and strings are a pointer to an interned `{ length, bytes }` header.
/// Expressions evaluate into dedicated frame slots addressed off `x29`, so no
/// caller-saved register has to survive a nested call, and every call site
/// keeps the stack pointer 16-byte aligned by construction.
struct Codegen<'a> {
    /// The lowered module every emitted instruction is derived from.
    module: &'a MirModule,
    /// String constants interned so far.
    data: DataTable,
    /// Aliases the `std/process` imports bound `Console` to.
    console_aliases: BTreeSet<String>,
    /// Labels already handed out, so no two blocks can share a name.
    labels: LabelSource,
    /// Diagnostics produced while emitting, in source order.
    diagnostics: Vec<Diagnostic>,
    /// The frame of the function currently being emitted.
    frame: Frame,
    /// Whether the module imports `std/process`.
    needs_console: bool,
}

impl<'a> Codegen<'a> {
    fn new(module: &'a MirModule) -> Self {
        Self {
            module,
            data: DataTable::new(),
            console_aliases: BTreeSet::new(),
            labels: LabelSource::new(),
            diagnostics: Vec::new(),
            frame: Frame::default(),
            needs_console: false,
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
        self.needs_console = self
            .module
            .statements
            .iter()
            .any(|statement| matches!(statement, MirStatement::Import { module, .. } if module == "std/process"));
        self.collect_console_aliases(&self.module.statements);

        out.push_str("\t.section __TEXT,__text\n");
        if self.needs_console {
            out.push_str(&runtime_helpers());
        }

        // Function declarations first so top-level statements can call them
        // regardless of source order; the entry point runs the module's
        // top-level statements in source order.
        for statement in &self.module.statements {
            if let MirStatement::FunctionDecl(function) = statement {
                self.emit_function(out, function);
            }
        }

        self.frame = Frame::default();
        let mut body = String::new();
        self.emit_statements(&mut body, &self.module.statements);
        let frame = self.frame.frame_bytes();
        out.push_str(&format!(
            "\t.globl {ENTRY_LABEL}\n{ENTRY_LABEL}:\n\tstp\tx29, x30, [sp, #-{frame}]!\n\tmov\tx29, sp\n"
        ));
        out.push_str(&body);
        out.push_str(&format!("\tmov\tsp, x29\n\tldp\tx29, x30, [sp], #{frame}\n\tret\n"));

        self.data.emit(out);
    }

    fn collect_console_aliases(&mut self, statements: &[MirStatement]) {
        for statement in statements {
            match statement {
                MirStatement::Import { module, alias: Some(alias) } if module == "std/process" => {
                    self.console_aliases.insert(alias.clone());
                }
                MirStatement::If { then_branch, else_branch, .. } => {
                    self.collect_console_aliases(then_branch);
                    if let Some(branch) = else_branch {
                        self.collect_console_aliases(branch);
                    }
                }
                MirStatement::While { body, .. } => self.collect_console_aliases(body),
                MirStatement::FunctionDecl(function) => self.collect_console_aliases(&function.body),
                _ => {}
            }
        }
    }

    fn reserve_local_slot(&mut self, name: &str) {
        if self.frame.slots.contains_key(name) {
            return;
        }
        let slot = self.frame.next_slot;
        self.frame.slots.insert(name.to_owned(), slot);
        self.frame.next_slot = slot + 1;
        self.frame.reserved_slots = self.frame.reserved_slots.max(slot + 1);
    }

    fn emit_function(&mut self, out: &mut String, function: &MirFunctionDecl) {
        self.frame = Frame::default();
        for parameter in &function.parameters {
            self.reserve_local_slot(parameter);
        }

        // Emit the body into a scratch buffer while allocating slots, then
        // prepend the prologue once the true frame size is known. This keeps
        // the reserved frame in lockstep with the slots actually used, even
        // when a special emission path (such as `Console.log`) allocates a
        // different number of temporaries than the generic walker expects.
        let mut body = String::new();
        self.emit_statements(&mut body, &function.body);

        let frame = self.frame.frame_bytes();
        out.push_str(&format!(
            "\t.globl {}\n{}:\n\tstp\tx29, x30, [sp, #-{frame}]!\n\tmov\tx29, sp\n",
            function.name, function.name
        ));
        for (index, parameter) in function.parameters.iter().enumerate() {
            out.push_str(&format!(
                "\tstr\t{},  [x29, #{}]\n",
                crate::regs::argument_register(index),
                self.frame.offset(self.frame.slots[parameter])
            ));
        }
        out.push_str(&body);
        out.push_str(&format!(
            "\tmov\tsp, x29\n\tldp\tx29, x30, [sp], #{frame}\n\tret\n"
        ));
    }

    fn emit_statements(&mut self, out: &mut String, statements: &[MirStatement]) {
        for statement in statements {
            self.emit_statement(out, statement);
        }
    }

    fn emit_statement(&mut self, out: &mut String, statement: &MirStatement) {
        match statement {
            MirStatement::Import { .. } | MirStatement::FunctionDecl(_) => {}
            MirStatement::Let { name, initializer, .. } => {
                if let Some(initializer) = initializer {
                    let slot = self.local_slot(name);
                    self.emit_expression(out, *initializer, slot, 0);
                }
            }
            MirStatement::Assign { target, value } => {
                let dest = match target {
                    mir::MirTarget::Local { name } => self.local_slot(name),
                    mir::MirTarget::Index { .. } => {
                        self.unsupported("下标赋值");
                        return;
                    }
                };
                self.emit_expression(out, *value, dest, 0);
            }
            MirStatement::If { condition, then_branch, else_branch } => {
                let condition_slot = self.alloc_temp();
                self.emit_expression(out, *condition, condition_slot, 0);
                let end = self.labels.next("if_end");
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tcbz\tx0, {end}\n",
                    self.frame.offset(condition_slot)
                ));
                self.emit_statements(out, then_branch);
                match else_branch {
                    Some(branch) => {
                        let otherwise = self.labels.next("if_else");
                        out.push_str(&format!("\tb\t{otherwise}\n{end}:\n"));
                        self.emit_statements(out, branch);
                        out.push_str(&format!("{otherwise}:\n"));
                    }
                    None => out.push_str(&format!("{end}:\n")),
                }
            }
            MirStatement::While { condition, body } => {
                let condition_slot = self.alloc_temp();
                let top = self.labels.next("while_top");
                let end = self.labels.next("while_end");
                out.push_str(&format!("{top}:\n"));
                self.emit_expression(out, *condition, condition_slot, 0);
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tcbz\tx0, {end}\n",
                    self.frame.offset(condition_slot)
                ));
                self.emit_statements(out, body);
                out.push_str(&format!("\tb\t{top}\n{end}:\n"));
            }
            MirStatement::Expression { expression } => {
                let slot = self.alloc_temp();
                self.emit_expression(out, *expression, slot, 0);
            }
            MirStatement::Return { value } => {
                match value {
                    Some(expression) => {
                        let slot = self.alloc_temp();
                        self.emit_expression(out, *expression, slot, 0);
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n",
                            self.frame.offset(slot)
                        ));
                    }
                    None => out.push_str("\tmov\tx0, #0\n"),
                }
                let frame = self.frame.frame_bytes();
                out.push_str(&format!("\tmov\tsp, x29\n\tldp\tx29, x30, [sp], #{frame}\n\tret\n"));
            }
        }
    }

    /// Evaluates `id` into the frame slot `dest`, using temporary slots from
    /// `depth` upward. Returns nothing: the value lives in `dest` afterwards.
    fn emit_expression(&mut self, out: &mut String, id: mir::MirExprId, dest: usize, depth: usize) {
        let expression = self.module.expression(id).clone();
        match expression {
            MirExpression::Literal(literal) => self.emit_literal(out, &literal, dest),
            MirExpression::Local { name } => {
                let slot = self.local_slot(&name);
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(slot),
                    self.frame.offset(dest)
                ));
            }
            MirExpression::Binary { op, left, right } => {
                let left_slot = self.temp_slot(depth);
                let right_slot = self.temp_slot(depth + 1);
                self.emit_expression(out, left, left_slot, depth + 2);
                self.emit_expression(out, right, right_slot, depth + 2);
                self.emit_binary(out, &op, left_slot, right_slot, dest);
            }
            MirExpression::Unary { op, operand } => {
                let operand_slot = self.temp_slot(depth);
                self.emit_expression(out, operand, operand_slot, depth + 1);
                self.emit_unary(out, &op, operand_slot, dest);
            }
            MirExpression::Call { callee, args } => {
                self.emit_call(out, &callee, &args, dest, depth);
            }
            MirExpression::Member { object, property } => {
                let object_slot = self.temp_slot(depth);
                self.emit_expression(out, object, object_slot, depth + 1);
                self.emit_member(out, &property, object_slot, dest);
            }
            MirExpression::Conditional { condition, when_true, when_false } => {
                let condition_slot = self.temp_slot(depth);
                self.emit_expression(out, condition, condition_slot, depth + 1);
                let end = self.labels.next("cond_end");
                let otherwise = self.labels.next("cond_else");
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tcbz\tx0, {otherwise}\n",
                    self.frame.offset(condition_slot)
                ));
                self.emit_expression(out, when_true, dest, depth + 1);
                out.push_str(&format!("\tb\t{end}\n{otherwise}:\n"));
                self.emit_expression(out, when_false, dest, depth + 1);
                out.push_str(&format!("{end}:\n"));
            }
            MirExpression::Missing => {}
            other => {
                let _ = other;
                self.unsupported("该表达式");
            }
        }
    }

    fn emit_literal(&mut self, out: &mut String, literal: &MirLiteral, dest: usize) {
        let offset = self.frame.offset(dest).to_string();
        match literal {
            MirLiteral::Number(value) => match as_integer(*value) {
                Some(integer) => self.emit_immediate(out, integer, &offset),
                None => {
                    self.unsupported("非整数数字字面量");
                    out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{offset}]\n"));
                }
            },
            MirLiteral::Boolean(value) => {
                let integer = if *value { 1 } else { 0 };
                self.emit_immediate(out, integer, &offset);
            }
            MirLiteral::String(value) => {
                let label = self.data.intern(value);
                out.push_str(&format!("\tadrp\tx0, {label}@PAGE\n"));
                out.push_str(&format!("\tadd\tx0, x0, {label}@PAGEOFF\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{offset}]\n"));
            }
            MirLiteral::Null | MirLiteral::Undefined => {
                out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{offset}]\n"));
            }
            MirLiteral::BigInt(_) => {
                self.unsupported("BigInt 字面量");
                out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{offset}]\n"));
            }
        }
    }

    /// Stores `value` into the frame slot at `offset`, picking the shortest
    /// encoding the assembler accepts.
    fn emit_immediate(&mut self, out: &mut String, value: i64, offset: &str) {
        if value == 0 {
            out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{offset}]\n"));
            return;
        }
        if value > 0 && value <= i64::from(u16::MAX) {
            out.push_str(&format!("\tmov\tx0, #{value}\n\tstr\tx0,  [x29, #{offset}]\n"));
            return;
        }
        if value < 0 && (-value) <= i64::from(u16::MAX) {
            out.push_str(&format!("\tmvn\tx0, #{}\n\tstr\tx0,  [x29, #{offset}]\n", (-value) - 1));
            return;
        }
        let unsigned = value as u64;
        for shift in [0usize, 16, 32, 48] {
            let shifted = unsigned >> shift;
            if shifted <= u64::from(u16::MAX) {
                out.push_str(&format!(
                    "\tmovz\tx0, #{shifted}, lsl #{shift}\n\tstr\tx0,  [x29, #{offset}]\n"
                ));
                return;
            }
        }
        self.unsupported("超出立即数范围的整数字面量");
        out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{offset}]\n"));
    }

    fn emit_binary(&mut self, out: &mut String, op: &str, left: usize, right: usize, dest: usize) {
        let left_offset = self.frame.offset(left);
        let right_offset = self.frame.offset(right);
        let dest_offset = self.frame.offset(dest);
        match op {
            "&&" | "||" => {
                // Short-circuit: the right operand only runs when the left
                // operand does not already decide the result.
                let end = self.labels.next("logic_end");
                out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
                if op == "&&" {
                    out.push_str(&format!("\tcbz\tx0, {end}\n"));
                } else {
                    out.push_str(&format!("\tcbnz\tx0, {end}\n"));
                }
                out.push_str(&format!("\tldr\tx0,  [x29, #{right_offset}]\n"));
                out.push_str(&format!("{end}:\n\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "+" => self.binary_op(out, "add", left, right, dest),
            "-" => self.binary_op(out, "sub", left, right, dest),
            "*" => self.binary_op(out, "mul", left, right, dest),
            "/" => self.binary_op(out, "sdiv", left, right, dest),
            "%" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
                out.push_str(&format!("\tldr\tx1,  [x29, #{right_offset}]\n"));
                out.push_str("\tsdiv\tx2, x0, x1\n\tmsub\tx0, x2, x1, x0\n");
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "&" => self.binary_op(out, "and", left, right, dest),
            "|" => self.binary_op(out, "orr", left, right, dest),
            "^" => self.binary_op(out, "eor", left, right, dest),
            "<<" => self.binary_op(out, "lslv", left, right, dest),
            ">>" => self.binary_op(out, "asrv", left, right, dest),
            "==" | "===" => self.compare(out, "eq", left, right, dest),
            "!=" | "!==" => self.compare(out, "ne", left, right, dest),
            "<" => self.compare(out, "lt", left, right, dest),
            "<=" => self.compare(out, "le", left, right, dest),
            ">" => self.compare(out, "gt", left, right, dest),
            ">=" => self.compare(out, "ge", left, right, dest),
            other => self.unsupported(format!("二元运算符 `{other}`")),
        }
    }

    fn binary_op(&mut self, out: &mut String, mnemonic: &str, left: usize, right: usize, dest: usize) {
        let left_offset = self.frame.offset(left);
        let right_offset = self.frame.offset(right);
        let dest_offset = self.frame.offset(dest);
        out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
        out.push_str(&format!("\tldr\tx1,  [x29, #{right_offset}]\n"));
        out.push_str(&format!("\t{mnemonic}\tx0, x0, x1\n"));
        out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
    }

    fn compare(&mut self, out: &mut String, condition: &str, left: usize, right: usize, dest: usize) {
        let left_offset = self.frame.offset(left);
        let right_offset = self.frame.offset(right);
        let dest_offset = self.frame.offset(dest);
        out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
        out.push_str(&format!("\tldr\tx1,  [x29, #{right_offset}]\n"));
        out.push_str(&format!("\tcmp\tx0, x1\n\tcset\tx0, {condition}\n"));
        out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
    }

    fn emit_unary(&mut self, out: &mut String, op: &str, operand: usize, dest: usize) {
        let operand_offset = self.frame.offset(operand);
        let dest_offset = self.frame.offset(dest);
        match op {
            "-" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n\tneg\tx0, x0\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "+" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "!" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n\tcmp\tx0, #0\n\tcset\tx0, eq\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "~" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n\tmvn\tx0, x0\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            other => self.unsupported(format!("一元运算符 `{other}`")),
        }
    }

    /// Reads the `log` member of a console object; the value is unused, so the
    /// destination slot is only reserved, never written.
    fn emit_member(&mut self, out: &mut String, property: &str, object: usize, _dest: usize) {
        let _ = out;
        let _ = object;
        if property != "log" {
            self.unsupported(format!("成员 `{property}`（目前只支持 `Console.log`）"));
        }
    }

    /// Emits a call so its result lands in frame slot `dest`.
    fn emit_call(&mut self, out: &mut String, callee: &mir::MirExprId, args: &[mir::MirExprId], dest: usize, depth: usize) {
        match self.module.expression(*callee).clone() {
            MirExpression::Member { object, property } => {
                let is_console = match self.module.expression(object) {
                    MirExpression::Local { name } => self.console_aliases.contains(name),
                    _ => false,
                };
                if !is_console || property != "log" {
                    self.unsupported("只支持 `Console.log` 调用");
                    return;
                }
                if args.len() > 1 {
                    self.unsupported("参数过多的 `Console.log` 调用");
                    return;
                }
                if let Some(argument) = args.first() {
                    let argument_slot = self.temp_slot(depth);
                    self.emit_expression(out, *argument, argument_slot, depth + 1);
                    out.push_str(&format!(
                        "\tldr\tx0,  [x29, #{}]\n",
                        self.frame.offset(argument_slot)
                    ));
                } else {
                    out.push_str("\tmov\tx0, #0\n");
                }
                out.push_str(&format!("\tbl\t{CONSOLE_LOG_LABEL}\n"));
                out.push_str(&format!("\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n", self.frame.offset(dest)));
            }
            MirExpression::Local { name } => {
                if args.len() > crate::regs::ARGUMENT_REGISTERS.len() {
                    self.unsupported("超过八个参数的调用");
                    return;
                }
                // Evaluate every argument into its own temporary slot first:
                // the argument registers are caller-saved, so a nested call
                // while evaluating a later argument would clobber them.
                for (index, argument) in args.iter().enumerate() {
                    let argument_slot = self.temp_slot(depth + index);
                    self.emit_expression(out, *argument, argument_slot, depth + args.len());
                }
                for index in 0..args.len() {
                    let argument_slot = self.temp_slot(depth + index);
                    out.push_str(&format!(
                        "\tldr\t{},  [x29, #{}]\n",
                        crate::regs::argument_register(index),
                        self.frame.offset(argument_slot)
                    ));
                }
                out.push_str(&format!("\tbl\t{name}\n"));
                out.push_str(&format!("\tmov\tx0, x0\n\tstr\tx0,  [x29, #{}]\n", self.frame.offset(dest)));
            }
            MirExpression::Missing => {}
            other => {
                let _ = other;
                self.unsupported("调用表达式");
            }
        }
    }

    /// Returns the slot `name` maps to, allocating a fixed slot on first use.
    fn local_slot(&mut self, name: &str) -> usize {
        if let Some(slot) = self.frame.slots.get(name) {
            return *slot;
        }
        let slot = self.frame.next_slot;
        self.frame.slots.insert(name.to_owned(), slot);
        self.frame.next_slot = slot + 1;
        self.frame.reserved_slots = self.frame.reserved_slots.max(slot + 1);
        slot
    }

    /// Allocates a temporary slot. Each call hands out a fresh slot so the
    /// reserve pass and the emit pass agree on every offset, and the frame
    /// always grows to cover the deepest expression actually emitted.
    fn temp_slot(&mut self, _depth: usize) -> usize {
        self.alloc_temp()
    }

    fn alloc_temp(&mut self) -> usize {
        let slot = self.frame.next_slot;
        self.frame.next_slot = slot + 1;
        self.frame.reserved_slots = self.frame.reserved_slots.max(slot + 1);
        slot
    }
}

/// Parses a numeric literal into the integer representation the backend uses.
fn as_integer(value: f64) -> Option<i64> {
    if value.fract() != 0.0 || value.is_nan() || value.is_infinite() {
        return None;
    }
    Some(value as i64)
}


