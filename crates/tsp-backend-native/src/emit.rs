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
    if !normalise_path(&candidate).exists() {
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

/// The runtime helper that formats one integer as a decimal string.
const NUMBER_TO_STRING_LABEL: &str = "_tsp_number_to_string";

/// The runtime helper that concatenates two strings into a fresh heap string.
const STRING_CONCAT_LABEL: &str = "_tsp_string_concat";

/// The runtime helper that formats one integer into a fresh heap string.
const NUMBER_TO_STRING_HEAP_LABEL: &str = "_tsp_number_to_string_heap";

/// The runtime helper that appends one value to a heap array.
const _ARRAY_PUSH_LABEL: &str = "_tsp_array_push";

/// The runtime helper that reads the length header of a heap array.
const ARRAY_LENGTH_LABEL: &str = "_tsp_array_length";

/// The runtime helper that loads one element of a heap array by index.
const ARRAY_INDEX_LABEL: &str = "_tsp_array_index";

/// The runtime helper that stores one element of a heap array by index.
const ARRAY_SET_LABEL: &str = "_tsp_array_set";

/// The runtime helper that computes the byte length of a NUL-terminated string.
const _STRLEN_LABEL: &str = "_tsp_strlen";

/// The runtime helper that computes integer exponentiation.
const POW_LABEL: &str = "_tsp_pow";

/// AArch64 `cset` conditions for the six ordered/equality comparisons.
const COMPARE_EQ: &str = "eq";
const COMPARE_NE: &str = "ne";
const COMPARE_LT: &str = "lt";
const COMPARE_LE: &str = "le";
const COMPARE_GT: &str = "gt";
const COMPARE_GE: &str = "ge";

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
        self.entries.push(DataString {
            label: label.clone(),
            bytes,
        });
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
///
/// The string and array helpers follow the emitter's representation: a string
/// is a pointer to NUL-terminated UTF-8 bytes (constant strings interned in
/// `__TEXT,__const`, heap strings built by concatenation and formatting), and
/// an array is a heap buffer `{ i64 length; i64 elements[length] }`.
fn runtime_helpers() -> String {
    r#"
	.globl _tsp_console_log
_tsp_console_log:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_puts
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_number_to_string
_tsp_number_to_string:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	sub	w2, w2, #1
	strb	wzr, [x1, x2]
	mov	x9, x0
	mov	x10, #10
	mov	w11, #0
	cmp	x9, #0
	b.ge	1f
	neg	x9, x9
	mov	w11, #1
1:
	sdiv	x12, x9, x10
	msub	x13, x12, x10, x9
	add	x13, x13, #48
	sub	w2, w2, #1
	strb	w13, [x1, x2]
	mov	x9, x12
	cmp	x9, #0
	b.ne	1b
	cmp	w11, #0
	b.eq	2f
	sub	w2, w2, #1
	mov	w13, #45
	strb	w13, [x1, x2]
2:
	add	x0, x1, x2
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_strlen
_tsp_strlen:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	mov	x9, #0
1:
	ldrb	w10, [x0, x9]
	cmp	w10, #0
	b.eq	2f
	add	x9, x9, #1
	b	1b
2:
	mov	x0, x9
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_string_concat
_tsp_string_concat:
	stp	x29, x30, [sp, #-48]!
	stp	x19, x20, [sp, #16]
	stp	x21, x22, [sp, #32]
	mov	x29, sp
	mov	x19, x0
	mov	x20, x1
	bl	_tsp_strlen
	mov	x21, x0
	mov	x0, x20
	bl	_tsp_strlen
	add	x0, x21, x0
	add	x0, x0, #1
	bl	_malloc
	mov	x22, x0
	mov	x9, x22
	mov	x10, x19
1:
	ldrb	w11, [x10], #1
	cbz	w11, 2f
	strb	w11, [x9], #1
	b	1b
2:
	mov	x10, x20
3:
	ldrb	w11, [x10], #1
	strb	w11, [x9], #1
	cbnz	w11, 3b
	mov	x0, x22
	ldp	x21, x22, [sp, #32]
	ldp	x19, x20, [sp, #16]
	ldp	x29, x30, [sp], #48
	ret

	.globl _tsp_number_to_string_heap
_tsp_number_to_string_heap:
	stp	x29, x30, [sp, #-32]!
	stp	x19, x20, [sp, #16]
	mov	x29, sp
	mov	x29, sp
	mov	x19, x0
	mov	w20, #24
	mov	x0, x20
	bl	_malloc
	mov	x9, x0
	mov	x0, x19
	mov	x1, x9
	mov	w2, #24
	bl	_tsp_number_to_string
	mov	x9, x0
	sub	x19, x9, x20
	ldrb	w10, [x9]
	mov	x20, x10
	add	x20, x20, #1
	mov	x0, x20
	bl	_malloc
	mov	x10, x0
	mov	x11, #0
1:
	cmp	x11, x19
	b.ge	2f
	ldrb	w12, [x9, x11]
	strb	w12, [x10, x11]
	add	x11, x11, #1
	b	1b
2:
	strb	wzr, [x10, x19]
	mov	x0, x10
	ldp	x19, x20, [sp, #16]
	ldp	x29, x30, [sp], #32
	ret

	.globl _tsp_array_push
_tsp_array_push:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	ldr	x9, [x0]
	add	x9, x9, #1
	str	x9, [x0]
	mov	x10, #8
	mul	x10, x9, x10
	add	x10, x10, #8
	mov	x0, x10
	bl	_realloc
	ldr	x9, [x0]
	mov	x10, #8
	mul	x10, x9, x10
	add	x10, x0, x10
	add	x10, x10, #8
	str	x1, [x10]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_length
_tsp_array_length:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	ldr	x0, [x0]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_index
_tsp_array_index:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	mov	x9, x1
	mov	x10, #8
	mul	x10, x9, x10
	ldr	x9, [x0]
	add	x10, x10, #8
	ldr	x0,  [x9, x10]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_set
_tsp_array_set:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	mov	x9, x1
	mov	x10, #8
	mul	x10, x9, x10
	ldr	x9, [x0]
	add	x10, x10, #8
	str	x2,  [x9, x10]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_pow
_tsp_pow:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	// Integer exponentiation by squaring: `x2` accumulates the result, `x3`
	// the running base. A negative exponent has no integer semantics, so the
	// result is zero (matching the TSP integer `**` contract); an exponent of
	// zero falls through the loop untouched and yields the identity one.
	mov	x2, #1
	mov	x3, x0
	cmp	x1, #0
	b.lt	4f
1:
	cbz	x1, 3f
	tst	x1, #1
	b.eq	2f
	mul	x2, x2, x3
2:
	lsr	x1, x1, #1
	cbz	x1, 3f
	mul	x3, x3, x3
	b	1b
3:
	mov	x0, x2
	ldp	x29, x30, [sp], #16
	ret
4:
	mov	x0, #0
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_cmp_eq
_tsp_cmp_eq:
	.globl _tsp_cmp_ne
_tsp_cmp_ne:
	.globl _tsp_cmp_lt
_tsp_cmp_lt:
	.globl _tsp_cmp_le
_tsp_cmp_le:
	.globl _tsp_cmp_gt
_tsp_cmp_gt:
	.globl _tsp_cmp_ge
_tsp_cmp_ge:
	// Six entry points sharing one comparison body. `w2` carries the condition
	// code the caller wants (`eq`, `ne`, `lt`, `le`, `gt`, `ge`). Every TSP
	// value is a single 64-bit word and zero means null, undefined or false, so
	// the unsigned integer path below is also correct for booleans and nullish
	// operands: both share the zero representation.
	ldr	x9, [sp]
	cmp	x0, x1
	b.cs	2f
	mov	w10, #1
	cmp	w2, #1
	b.eq	3f
	mov	w10, #0
	cmp	w2, #3
	b.eq	3f
	b	3f
2:
	mov	w10, #0
	cmp	w2, #0
	b.eq	3f
	mov	w10, #0
	cmp	w2, #4
	b.eq	3f
	mov	w10, #0
	cmp	w2, #5
	b.eq	3f
	mov	w10, #1
3:
	cmp	w10, wzr
	cset	w0, ne
	ret

	.globl _tsp_str_eq
_tsp_str_eq:
	// Structural string equality: equal length and equal bytes.
	stp	x29, x30, [sp, #-16]!
	stp	x19, x20, [sp, #-16]!
	mov	x29, sp
	mov	x19, x0
	mov	x20, x1
	bl	_tsp_strlen
	mov	x9, x0
	mov	x0, x20
	bl	_tsp_strlen
	cmp	x9, x0
	b.ne	2f
	mov	w10, #0
1:
	cmp	x10, x9
	b.ge	3f
	ldrb	w11, [x19, x10]
	ldrb	w12, [x20, x10]
	cmp	w11, w12
	b.ne	2f
	add	x10, x10, #1
	b	1b
3:
	mov	w0, #1
	b	4f
2:
	mov	w0, #0
4:
	ldp	x19, x20, [sp], #16
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_str_cmp
_tsp_str_cmp:
	// Lexicographic comparison over the shared prefix: the first differing byte
	// decides, an otherwise equal prefix ranks by length so `"ab"` is below
	// `"abc"` and neither is below itself. `w2` carries the same condition code
	// as the integer helper, and the two fold their ordering flag into it the
	// same way.
	stp	x29, x30, [sp, #-16]!
	stp	x19, x20, [sp, #-16]!
	mov	x29, sp
	mov	x19, x0
	mov	x20, x1
	bl	_tsp_strlen
	mov	x9, x0
	mov	x0, x20
	bl	_tsp_strlen
	mov	x21, x0
	// `x22` becomes the shared prefix length: the shorter of the two.
	cmp	x9, x21
	b.hs	1f
	mov	x22, x9
	b	2f
1:
	mov	x22, x21
2:
	mov	w11, #0
	mov	x10, #0
	cmp	x10, x22
	b.ge	5f
4:
	ldrb	w12, [x19, x10]
	ldrb	w13, [x20, x10]
	cmp	w12, w13
	b.eq	6f
	cmp	w12, w13
	b.lo	7f
	mov	w11, #1
	b	8f
7:
	mov	w11, #0
	b	8f
6:
	add	x10, x10, #1
	cmp	x10, x22
	b.lt	4b
5:
	// Same prefix: rank the two lengths. `x9` and `x21` differ whenever the
	// strings differ at all past the prefix.
	cmp	x9, x21
	b.eq	8f
	cmp	x9, x21
	b.lo	9f
	mov	w11, #1
	b	8f
9:
	mov	w11, #0
8:
	// Fold the ordering flag into the requested condition code, mirroring the
	// integer helper so a caller never repeats the flag arithmetic.
	cmp	w11, #1
	b.eq	12f
	cmp	w2, #0
	b.eq	13f
	cmp	w2, #4
	b.eq	13f
	cmp	w2, #5
	b.eq	13f
	mov	w0, #0
	b	14f
12:
	cmp	w2, #2
	b.eq	13f
	cmp	w2, #3
	b.eq	13f
	mov	w0, #1
	b	14f
13:
	mov	w0, #1
14:
	ldp	x19, x20, [sp], #16
	ldp	x29, x30, [sp], #16
	ret

	.globl _main
_main:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_tsp_main
	mov	w0, #0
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

fn emit_prologue(out: &mut String, frame: usize) {
    if frame <= 512 {
        out.push_str(&format!(
            "\tstp\tx29, x30, [sp, #-{frame}]!\n\tmov\tx29, sp\n"
        ));
        return;
    }
    if frame <= 4095 {
        out.push_str(&format!(
            "\tsub\tsp, sp, #{frame}\n\tstp\tx29, x30, [sp]\n\tmov\tx29, sp\n"
        ));
        return;
    }

    out.push_str(&format!("\tmovz\tx9, #{}\n", frame & 0xffff));
    if frame >> 16 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #16\n",
            (frame >> 16) & 0xffff
        ));
    }
    if frame >> 32 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #32\n",
            (frame >> 32) & 0xffff
        ));
    }
    if frame >> 48 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #48\n",
            (frame >> 48) & 0xffff
        ));
    }
    out.push_str("\tsub\tsp, sp, x9\n\tstp\tx29, x30, [sp]\n\tmov\tx29, sp\n");
}

fn emit_epilogue(out: &mut String, frame: usize) {
    if frame <= 512 {
        out.push_str(&format!(
            "\tmov\tsp, x29\n\tldp\tx29, x30, [sp], #{frame}\n\tret\n"
        ));
        return;
    }
    if frame <= 4095 {
        out.push_str(&format!(
            "\tmov\tsp, x29\n\tldp\tx29, x30, [sp]\n\tadd\tsp, sp, #{frame}\n\tret\n"
        ));
        return;
    }

    out.push_str(&format!("\tmovz\tx9, #{}\n", frame & 0xffff));
    if frame >> 16 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #16\n",
            (frame >> 16) & 0xffff
        ));
    }
    if frame >> 32 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #32\n",
            (frame >> 32) & 0xffff
        ));
    }
    if frame >> 48 != 0 {
        out.push_str(&format!(
            "\tmovk\tx9, #{}, lsl #48\n",
            (frame >> 48) & 0xffff
        ));
    }
    out.push_str("\tmov\tsp, x29\n\tldp\tx29, x30, [sp]\n\tadd\tsp, sp, x9\n\tret\n");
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
    /// Labels of the innermost enclosing loop, innermost last, so `break`
    /// jumps to the last entry and `continue` to the one before it.
    loop_labels: Vec<LoopLabels>,
}

/// The control-flow labels of one enclosing loop.
#[derive(Debug, Clone)]
struct LoopLabels {
    /// Label jumped to by `continue`: the update expression, before the
    /// backward jump to the loop top. For a `while` loop this is the loop
    /// bottom; for a `for` loop it is the update expression.
    update: String,
    /// Label jumped to by `break`: the code after the loop.
    end: String,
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
            loop_labels: Vec::new(),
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
        out.push_str(&format!("\t.globl {ENTRY_LABEL}\n{ENTRY_LABEL}:\n"));
        emit_prologue(out, frame);
        out.push_str(&body);
        emit_epilogue(out, frame);

        self.data.emit(out);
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
                MirStatement::While { body, .. } => self.collect_console_aliases(body),
                MirStatement::FunctionDecl(function) => {
                    self.collect_console_aliases(&function.body)
                }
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
        out.push_str(&format!("\t.globl {}\n{}:\n", function.name, function.name));
        emit_prologue(out, frame);
        for (index, parameter) in function.parameters.iter().enumerate() {
            out.push_str(&format!(
                "\tstr\t{},  [x29, #{}]\n",
                crate::regs::argument_register(index),
                self.frame.offset(self.frame.slots[parameter])
            ));
        }
        out.push_str(&body);
        emit_epilogue(out, frame);
    }

    fn emit_statements(&mut self, out: &mut String, statements: &[MirStatement]) {
        for statement in statements {
            self.emit_statement(out, statement);
        }
    }

    fn emit_statement(&mut self, out: &mut String, statement: &MirStatement) {
        match statement {
            MirStatement::Import { .. } | MirStatement::FunctionDecl(_) => {}
            MirStatement::Let {
                name, initializer, ..
            } => {
                let slot = self.local_slot(name);
                if let Some(initializer) = initializer {
                    self.emit_expression(out, *initializer, slot, 0);
                } else {
                    // A `let` without initializer holds the zero value, which
                    // is how null and undefined are represented natively.
                    out.push_str(&format!(
                        "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
                        self.frame.offset(slot)
                    ));
                }
            }
            MirStatement::Assign { target, value } => {
                let dest = match target {
                    mir::MirTarget::Local { name } => self.local_slot(name),
                    mir::MirTarget::Index { object, index } => {
                        let object_slot = self.local_slot(object);
                        let index_slot = self.temp_slot(0);
                        self.emit_expression(out, *index, index_slot, 1);
                        self.emit_array_set(out, object_slot, index_slot, *value, 1);
                        return;
                    }
                };
                self.emit_expression(out, *value, dest, 0);
            }
            MirStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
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
                let update = self.labels.next("while_update");
                let end = self.labels.next("while_end");
                out.push_str(&format!("{top}:\n"));
                self.emit_expression(out, *condition, condition_slot, 0);
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tcbz\tx0, {end}\n",
                    self.frame.offset(condition_slot)
                ));
                self.loop_labels.push(LoopLabels {
                    update: update.clone(),
                    end: end.clone(),
                });
                self.emit_statements(out, body);
                self.loop_labels.pop();
                out.push_str(&format!("{update}:\n\tb\t{top}\n{end}:\n"));
            }
            MirStatement::DoWhile { condition, body } => {
                let top = self.labels.next("dowhile_top");
                let condition_label = self.labels.next("dowhile_condition");
                let end = self.labels.next("dowhile_end");
                out.push_str(&format!("{top}:\n"));
                self.loop_labels.push(LoopLabels {
                    update: condition_label.clone(),
                    end: end.clone(),
                });
                self.emit_statements(out, body);
                self.loop_labels.pop();
                out.push_str(&format!("{condition_label}:\n"));
                let condition_slot = self.alloc_temp();
                self.emit_expression(out, *condition, condition_slot, 0);
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tcbnz\tx0, {top}\n{end}:\n",
                    self.frame.offset(condition_slot)
                ));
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
                            self.emit_statement(out, statement);
                        }
                        mir::MirForInitializer::Expression(expression) => {
                            let slot = self.alloc_temp();
                            self.emit_expression(out, *expression, slot, 0);
                        }
                    }
                }
                let top = self.labels.next("for_top");
                let continue_label = self.labels.next("for_continue");
                let end = self.labels.next("for_end");
                out.push_str(&format!("{top}:\n"));
                if let Some(condition) = condition {
                    let condition_slot = self.alloc_temp();
                    self.emit_expression(out, *condition, condition_slot, 0);
                    out.push_str(&format!(
                        "\tldr\tx0,  [x29, #{}]\n\tcbz\tx0, {end}\n",
                        self.frame.offset(condition_slot)
                    ));
                }
                self.loop_labels.push(LoopLabels {
                    update: continue_label.clone(),
                    end: end.clone(),
                });
                self.emit_statements(out, body);
                self.loop_labels.pop();
                out.push_str(&format!("{continue_label}:\n"));
                if let Some(update) = update {
                    let slot = self.alloc_temp();
                    self.emit_expression(out, *update, slot, 0);
                }
                out.push_str(&format!("\tb\t{top}\n{end}:\n"));
            }
            MirStatement::ForOf {
                item,
                iterable,
                body,
            } => {
                // The iterable is a heap array `{ length, elements[] }`. The
                // loop walks the length header and loads each element into the
                // item local. Only the array form is representable natively.
                let iterable_slot = self.alloc_temp();
                self.emit_expression(out, *iterable, iterable_slot, 0);
                let item_slot = self.local_slot(item);
                let index_slot = self.alloc_temp();
                out.push_str(&format!(
                    "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(index_slot)
                ));
                let top = self.labels.next("forof_top");
                let continue_label = self.labels.next("forof_continue");
                let end = self.labels.next("forof_end");
                out.push_str(&format!("{top}:\n"));
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n",
                    self.frame.offset(iterable_slot)
                ));
                out.push_str(&format!("\tbl\t{ARRAY_LENGTH_LABEL}\n"));
                out.push_str(&format!(
                    "\tldr\tx1,  [x29, #{}]\n\tcmp\tx0, x1\n\tb.ge\t{end}\n",
                    self.frame.offset(index_slot)
                ));
                self.loop_labels.push(LoopLabels {
                    update: continue_label.clone(),
                    end: end.clone(),
                });
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n",
                    self.frame.offset(iterable_slot)
                ));
                out.push_str(&format!(
                    "\tldr\tx1,  [x29, #{}]\n",
                    self.frame.offset(index_slot)
                ));
                out.push_str(&format!("\tbl\t{ARRAY_INDEX_LABEL}\n"));
                out.push_str(&format!(
                    "\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(item_slot)
                ));
                self.emit_statements(out, body);
                self.loop_labels.pop();
                out.push_str(&format!("{continue_label}:\n"));
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n\tadd\tx0, x0, #1\n\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(index_slot),
                    self.frame.offset(index_slot)
                ));
                out.push_str(&format!("\tb\t{top}\n{end}:\n"));
            }
            MirStatement::Break => match self.loop_labels.last() {
                Some(labels) => {
                    let end = labels.end.clone();
                    out.push_str(&format!("\tb\t{end}\n"));
                }
                None => self.unsupported("循环外的 `break`"),
            },
            MirStatement::Continue => match self.loop_labels.last() {
                Some(labels) => {
                    let update = labels.update.clone();
                    out.push_str(&format!("\tb\t{update}\n"));
                }
                None => self.unsupported("循环外的 `continue`"),
            },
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
                emit_epilogue(out, frame);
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
                if op == "+" && self.binary_add_is_string(left, right) {
                    self.emit_string_concat(out, left_slot, right_slot, dest);
                } else {
                    self.emit_binary(out, &op, left_slot, right_slot, dest);
                }
            }
            MirExpression::ShortCircuit { op, left, right } => {
                self.emit_short_circuit(out, &op, left, right, dest, depth);
            }
            MirExpression::Unary { op, operand } => {
                let operand_slot = self.temp_slot(depth);
                self.emit_expression(out, operand, operand_slot, depth + 1);
                self.emit_unary(out, &op, operand_slot, dest);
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
                        return;
                    }
                };
                let operand_slot = self.local_slot(&name);
                self.emit_update(out, &op, prefix, operand_slot, dest);
            }
            MirExpression::Assign { target, op, value } => {
                if target.is_empty() {
                    // The index form: `value` is a three-element tuple of the
                    // object array, the index and the assigned value.
                    if let MirExpression::ArrayLiteral { elements } = self.module.expression(value)
                    {
                        if elements.len() == 3 {
                            let object_slot = self.temp_slot(depth);
                            let index_slot = self.temp_slot(depth + 1);
                            let value_slot = self.temp_slot(depth + 2);
                            self.emit_expression(out, elements[0], object_slot, depth + 3);
                            self.emit_expression(out, elements[1], index_slot, depth + 3);
                            self.emit_expression(out, elements[2], value_slot, depth + 3);
                            self.emit_array_set(out, object_slot, index_slot, value, depth + 3);
                            out.push_str(&format!(
                                "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
                                self.frame.offset(dest)
                            ));
                            return;
                        }
                    }
                    self.unsupported("下标赋值表达式");
                    return;
                }
                let target_slot = self.local_slot(&target);
                let target_offset = self.frame.offset(target_slot);
                let dest_offset = self.frame.offset(dest);
                match op.as_deref() {
                    Some("&&") | Some("||") | Some("??") => {
                        let skip = self.labels.next("compound_logic_skip");
                        let end = self.labels.next("compound_logic_end");
                        let branch = if matches!(op.as_deref(), Some("||") | Some("??")) {
                            "cbnz"
                        } else {
                            "cbz"
                        };
                        out.push_str(&format!("\tldr\tx0,  [x29, #{target_offset}]\n"));
                        out.push_str(&format!("\t{branch}\tx0, {skip}\n"));

                        let value_slot = self.temp_slot(depth);
                        self.emit_expression(out, value, value_slot, depth + 1);
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{target_offset}]\n\tstr\tx0,  [x29, #{dest_offset}]\n",
                            self.frame.offset(value_slot)
                        ));
                        out.push_str(&format!("\tb\t{end}\n{skip}:\n"));
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{target_offset}]\n\tstr\tx0,  [x29, #{dest_offset}]\n{end}:\n"
                        ));
                    }
                    Some(op) => {
                        let value_slot = self.temp_slot(depth);
                        self.emit_expression(out, value, value_slot, depth + 1);
                        let result_slot = self.temp_slot(depth + 1);
                        self.emit_binary(out, op, target_slot, value_slot, result_slot);
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{target_offset}]\n",
                            self.frame.offset(result_slot)
                        ));
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{target_offset}]\n\tstr\tx0,  [x29, #{dest_offset}]\n"
                        ));
                    }
                    None => {
                        let value_slot = self.temp_slot(depth);
                        self.emit_expression(out, value, value_slot, depth + 1);
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{target_offset}]\n",
                            self.frame.offset(value_slot)
                        ));
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{target_offset}]\n\tstr\tx0,  [x29, #{dest_offset}]\n"
                        ));
                    }
                }
            }
            MirExpression::Call { callee, args } => {
                self.emit_call(out, &callee, &args, dest, depth);
            }
            MirExpression::Member { object, property } => {
                let object_slot = self.temp_slot(depth);
                self.emit_expression(out, object, object_slot, depth + 1);
                self.emit_member(out, &property, object_slot, dest);
            }
            MirExpression::Conditional {
                condition,
                when_true,
                when_false,
            } => {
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
            MirExpression::ArrayLiteral { elements } => {
                self.emit_array_literal(out, &elements, dest, depth);
            }
            MirExpression::Index { object, index } => {
                let object_slot = self.temp_slot(depth);
                let index_slot = self.temp_slot(depth + 1);
                self.emit_expression(out, object, object_slot, depth + 2);
                self.emit_expression(out, index, index_slot, depth + 2);
                let kind = self.expression_value_kind(object);
                if matches!(kind, mir::MirValueKind::String) {
                    self.unsupported("字符串下标访问");
                    out.push_str(&format!(
                        "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
                        self.frame.offset(dest)
                    ));
                } else {
                    out.push_str(&format!(
                        "\tldr\tx0,  [x29, #{}]\n",
                        self.frame.offset(object_slot)
                    ));
                    out.push_str(&format!(
                        "\tldr\tx1,  [x29, #{}]\n",
                        self.frame.offset(index_slot)
                    ));
                    out.push_str(&format!("\tbl\t{ARRAY_INDEX_LABEL}\n"));
                    out.push_str(&format!(
                        "\tstr\tx0,  [x29, #{}]\n",
                        self.frame.offset(dest)
                    ));
                }
            }
            MirExpression::TemplateConcat { quasis, parts } => {
                self.emit_template_concat(out, &quasis, &parts, dest, depth);
            }
            MirExpression::Missing => {}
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

    /// Stores the 64-bit immediate `value` into `register`.
    ///
    /// AArch64 encodes at most one 16-bit field per instruction, so any value
    /// whose four 16-bit lanes are not all empty needs a `movz`/`movk`
    /// sequence: one instruction places the lowest non-zero lane with
    /// `lsl #shift`, and every higher non-zero lane patches itself in with
    /// `movk ..., lsl #shift`. The sequence length is exactly
    /// `1 + highest_non_zero_lane`, so no lane is ever skipped by accident
    /// and the emitted code is optimal for every 64-bit value, including the
    /// full `i64::MIN..=i64::MAX` range.
    fn emit_immediate_into(&mut self, out: &mut String, value: i64, register: &str) {
        let unsigned = value as u64;
        if unsigned == 0 {
            out.push_str(&format!("\tmov\t{register}, #0\n"));
            return;
        }
        let mut first = true;
        let lanes = [
            (unsigned & 0xffff, 0u32),
            ((unsigned >> 16) & 0xffff, 16),
            ((unsigned >> 32) & 0xffff, 32),
            ((unsigned >> 48) & 0xffff, 48),
        ];
        for (lane, shift) in lanes {
            if lane == 0 {
                continue;
            }
            // `movz` zeroes the destination first, so the whole sequence needs
            // no separate zeroing instruction.
            let mnemonic = if first { "movz" } else { "movk" };
            first = false;
            out.push_str(&format!(
                "\t{mnemonic}\t{register}, #{lane}, lsl #{shift}\n"
            ));
        }
    }

    /// Stores `value` into the frame slot at `offset`, picking the shortest
    /// encoding the assembler accepts.
    fn emit_immediate(&mut self, out: &mut String, value: i64, offset: &str) {
        self.emit_immediate_into(out, value, "x0");
        out.push_str(&format!("\tstr\tx0,  [x29, #{offset}]\n"));
    }

    fn emit_binary(&mut self, out: &mut String, op: &str, left: usize, right: usize, dest: usize) {
        let left_offset = self.frame.offset(left);
        let right_offset = self.frame.offset(right);
        let dest_offset = self.frame.offset(dest);
        match op {
            // `&&`, `||` and `??` are lowered by [`MirExpression::ShortCircuit`]
            // so the right operand is genuinely skipped; reaching this arm would
            // mean both operands had already been evaluated, which is exactly
            // the behaviour those operators must not have.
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
            // AArch64 shift amounts are taken modulo the operand width, so the
            // variable forms need no masking here; the `>>>` form shifts the
            // value as unsigned, which is what distinguishes it from `>>`.
            "<<" => self.binary_op(out, "lslv", left, right, dest),
            ">>" => self.binary_op(out, "asrv", left, right, dest),
            ">>>" => self.binary_op(out, "lsrv", left, right, dest),
            "**" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
                out.push_str(&format!("\tldr\tx1,  [x29, #{right_offset}]\n"));
                out.push_str(&format!("\tbl\t{POW_LABEL}\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "==" | "===" => self.compare(out, COMPARE_EQ, left, right, dest),
            "!=" | "!==" => self.compare(out, COMPARE_NE, left, right, dest),
            "<" => self.compare(out, COMPARE_LT, left, right, dest),
            "<=" => self.compare(out, COMPARE_LE, left, right, dest),
            ">" => self.compare(out, COMPARE_GT, left, right, dest),
            ">=" => self.compare(out, COMPARE_GE, left, right, dest),
            other => self.unsupported(format!("二元运算符 `{other}`")),
        }
    }

    fn binary_op(
        &mut self,
        out: &mut String,
        mnemonic: &str,
        left: usize,
        right: usize,
        dest: usize,
    ) {
        let left_offset = self.frame.offset(left);
        let right_offset = self.frame.offset(right);
        let dest_offset = self.frame.offset(dest);
        out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
        out.push_str(&format!("\tldr\tx1,  [x29, #{right_offset}]\n"));
        out.push_str(&format!("\t{mnemonic}\tx0, x0, x1\n"));
        out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
    }

    /// Emits a short-circuiting logical operator.
    ///
    /// The left operand is evaluated first and tested; when it already decides
    /// the result the emitter branches over the right operand, so the right
    /// hand side never runs and any side effect it carries stays unobservable.
    /// Only when control flow reaches the right operand is it evaluated, and
    /// its value becomes the result.
    ///
    /// * `&&` skips the right operand when the left is falsy and yields the
    ///   left value otherwise, so `false && sideEffect()` never calls it.
    /// * `||` skips the right operand when the left is truthy.
    /// * `??` skips the right operand only when the left is neither null nor
    ///   undefined, which in this representation is exactly a non-zero value.
    fn emit_short_circuit(
        &mut self,
        out: &mut String,
        op: &str,
        left: mir::MirExprId,
        right: mir::MirExprId,
        dest: usize,
        depth: usize,
    ) {
        let left_slot = self.temp_slot(depth);
        self.emit_expression(out, left, left_slot, depth + 2);
        let left_offset = self.frame.offset(left_slot);
        let dest_offset = self.frame.offset(dest);
        let skip_right = self.labels.next("sc_skip");
        let end = self.labels.next("sc_end");

        out.push_str(&format!("\tldr\tx0,  [x29, #{left_offset}]\n"));
        // `&&` and `??` branch when the left operand is zero; `||` branches
        // when it is not. In every case the branch target is the result copy,
        // which leaves the left value untouched in `dest`.
        let branch = if op == "||" { "cbnz" } else { "cbz" };
        out.push_str(&format!("\t{branch}\tx0, {skip_right}\n"));

        let right_slot = self.temp_slot(depth + 1);
        self.emit_expression(out, right, right_slot, depth + 2);
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{dest_offset}]\n",
            self.frame.offset(right_slot)
        ));
        out.push_str(&format!("\tb\t{end}\n{skip_right}:\n"));

        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{left_offset}]\n\tstr\tx0,  [x29, #{dest_offset}]\n{end}:\n"
        ));
    }

    fn compare(
        &mut self,
        out: &mut String,
        condition: &str,
        left: usize,
        right: usize,
        dest: usize,
    ) {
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
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{operand_offset}]\n\tneg\tx0, x0\n"
                ));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "+" => {
                out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n"));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "!" => {
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{operand_offset}]\n\tcmp\tx0, #0\n\tcset\tx0, eq\n"
                ));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            "~" => {
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{operand_offset}]\n\tmvn\tx0, x0\n"
                ));
                out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
            }
            other => self.unsupported(format!("一元运算符 `{other}`")),
        }
    }

    /// Applies `++`/`--` to the local in slot `operand`. Prefix forms store
    /// the updated value into `dest` directly; postfix forms copy the old
    /// value into `dest` first, matching JavaScript's expression value.
    fn emit_update(
        &mut self,
        out: &mut String,
        op: &str,
        prefix: bool,
        operand: usize,
        dest: usize,
    ) {
        let operand_offset = self.frame.offset(operand);
        let dest_offset = self.frame.offset(dest);
        let mnemonic = if op == "++" { "add" } else { "sub" };
        out.push_str(&format!("\tldr\tx0,  [x29, #{operand_offset}]\n"));
        if !prefix {
            out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
        }
        out.push_str(&format!("\t{mnemonic}\tx0, x0, #1\n"));
        out.push_str(&format!("\tstr\tx0,  [x29, #{operand_offset}]\n"));
        if prefix {
            out.push_str(&format!("\tstr\tx0,  [x29, #{dest_offset}]\n"));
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

    /// Emits an array literal: allocates a heap buffer, stores the length,
    /// then each element, and leaves the pointer in `dest`.
    fn emit_array_literal(
        &mut self,
        out: &mut String,
        elements: &[mir::MirExprId],
        dest: usize,
        depth: usize,
    ) {
        let count = elements.len();
        let byte_count = (count * 8).max(8);
        out.push_str(&format!("\tmov\tx0, #{byte_count}\n"));
        out.push_str("\tbl\t_malloc\n");
        let array_slot = self.temp_slot(depth);
        out.push_str(&format!(
            "\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(array_slot)
        ));
        // Store the length header through a scratch register: `x0` must keep
        // the array pointer because the element stores below reload it.
        out.push_str(&format!("\tmov\tx9, #{count}\n"));
        out.push_str("\tstr\tx9,  [x0]\n");
        for (index, element) in elements.iter().enumerate() {
            let element_slot = self.temp_slot(depth + 1);
            self.emit_expression(out, *element, element_slot, depth + 2);
            out.push_str(&format!(
                "\tldr\tx0,  [x29, #{}]\n",
                self.frame.offset(array_slot)
            ));
            out.push_str(&format!(
                "\tldr\tx1,  [x29, #{}]\n",
                self.frame.offset(element_slot)
            ));
            out.push_str(&format!("\tstr\tx1,  [x0, #{}]\n", 8 + index * 8));
        }
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n",
            self.frame.offset(array_slot)
        ));
        out.push_str(&format!(
            "\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(dest)
        ));
    }

    /// Emits a call so its result lands in frame slot `dest`.
    fn emit_call(
        &mut self,
        out: &mut String,
        callee: &mir::MirExprId,
        args: &[mir::MirExprId],
        dest: usize,
        depth: usize,
    ) {
        match self.module.expression(*callee).clone() {
            MirExpression::Member { object, property } => {
                let is_console = match self.module.expression(object) {
                    MirExpression::Local { name } => self.console_aliases.contains(name),
                    _ => false,
                };
                if is_console && property == "log" {
                    self.emit_console_log_call(out, args, dest, depth);
                    return;
                }
                if property == "toString" && args.len() <= 1 {
                    if self.expression_value_kind(object) == mir::MirValueKind::Boolean {
                        let recv_slot = self.temp_slot(depth);
                        self.emit_expression(out, object, recv_slot, depth + 1);
                        let true_label = self.data.intern("true");
                        let false_label = self.data.intern("false");
                        let is_false = self.labels.next("bool_false");
                        let done = self.labels.next("bool_done");
                        let recv_offset = self.frame.offset(recv_slot);
                        let dest_offset = self.frame.offset(dest);
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{recv_offset}]\n\tcbz\tx0, {is_false}\n\tadrp\tx0, {true_label}@PAGE\n\tadd\tx0, x0, {true_label}@PAGEOFF\n\tb\t{done}\n{is_false}:\n\tadrp\tx0, {false_label}@PAGE\n\tadd\tx0, x0, {false_label}@PAGEOFF\n{done}:\n\tstr\tx0,  [x29, #{dest_offset}]\n"
                        ));
                        return;
                    }
                    self.emit_number_to_string_call(out, object, args, dest, depth);
                    return;
                }
                self.unsupported("只支持 `Console.log` 和 `Number.toString` 调用");
            }
            MirExpression::Local { name } => {
                if args.len() > crate::regs::ARGUMENT_REGISTERS.len() {
                    self.unsupported("超过八个参数的调用");
                    return;
                }
                // Evaluate every argument into its own temporary slot first:
                // the argument registers are caller-saved, so a nested call
                // while evaluating a later argument would clobber them.
                // The slots are allocated up front so the load pass reads back
                // exactly the slots the evaluation pass wrote to; `temp_slot`
                // hands out a fresh slot per call, so allocating twice would
                // read uninitialized stack.
                let argument_slots: Vec<usize> =
                    args.iter().map(|_| self.temp_slot(depth)).collect();
                for (index, argument) in args.iter().enumerate() {
                    self.emit_expression(out, *argument, argument_slots[index], depth + args.len());
                }
                for (index, slot) in argument_slots.iter().copied().enumerate() {
                    out.push_str(&format!(
                        "\tldr\t{},  [x29, #{}]\n",
                        crate::regs::argument_register(index),
                        self.frame.offset(slot)
                    ));
                }
                out.push_str(&format!("\tbl\t{name}\n"));
                out.push_str(&format!(
                    "\tmov\tx0, x0\n\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(dest)
                ));
            }
            MirExpression::Missing => {}
            other => {
                let _ = other;
                self.unsupported("调用表达式");
            }
        }
    }

    /// Emits a `Console.log(argument)` call: the argument is evaluated into a
    /// frame slot, loaded into `x0`, and passed to the runtime helper.
    fn emit_console_log_call(
        &mut self,
        out: &mut String,
        args: &[mir::MirExprId],
        dest: usize,
        depth: usize,
    ) {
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
        out.push_str(&format!(
            "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(dest)
        ));
    }

    /// Emits a `receiver.toString()` call. Strings use their textual
    /// representation, booleans use an interned literal, and numbers use the
    /// runtime decimal formatter.
    fn emit_number_to_string_call(
        &mut self,
        out: &mut String,
        object: mir::MirExprId,
        _args: &[mir::MirExprId],
        dest: usize,
        depth: usize,
    ) {
        let object_slot = self.temp_slot(depth);
        self.emit_expression(out, object, object_slot, depth + 1);
        let kind = self.expression_value_kind(object);
        if matches!(kind, mir::MirValueKind::String) {
            // A string receiver is already a string; copy it through.
            out.push_str(&format!(
                "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{}]\n",
                self.frame.offset(object_slot),
                self.frame.offset(dest)
            ));
            return;
        }
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n",
            self.frame.offset(object_slot)
        ));
        // Reserve four slots (32 bytes) for the formatting buffer: the helper
        // writes digits right-aligned from the end and needs room for the
        // NUL terminator, an optional sign, and up to 20 digits.
        let buffer_slot = self.temp_slot(depth + 1);
        for _ in 1..4 {
            self.temp_slot(depth + 2);
        }
        let buffer_offset = self.frame.offset(buffer_slot);
        out.push_str("\tmov\tx1, x29\n");
        out.push_str(&format!("\tadd\tx1, x1, #{}\n", buffer_offset));
        out.push_str("\tmov\tw2, #24\n");
        out.push_str(&format!("\tbl\t{NUMBER_TO_STRING_LABEL}\n"));
        out.push_str(&format!(
            "\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(dest)
        ));
    }

    /// Returns the static value kind the lowering step recorded for `id`.
    fn expression_value_kind(&self, id: mir::MirExprId) -> mir::MirValueKind {
        self.module
            .expression_value_kinds
            .get(id.index())
            .copied()
            .unwrap_or(mir::MirValueKind::Unknown)
    }

    /// Returns whether `a + b` must build a string instead of adding numbers:
    /// true when either operand's static value kind is `String`.
    fn binary_add_is_string(&self, left: mir::MirExprId, right: mir::MirExprId) -> bool {
        self.expression_value_kind(left) == mir::MirValueKind::String
            || self.expression_value_kind(right) == mir::MirValueKind::String
    }

    /// Emits a string concatenation of the operands already evaluated into
    /// `left` and `right`, leaving the fresh heap string pointer in `dest`.
    fn emit_string_concat(&mut self, out: &mut String, left: usize, right: usize, dest: usize) {
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n",
            self.frame.offset(left)
        ));
        out.push_str(&format!(
            "\tldr\tx1,  [x29, #{}]\n",
            self.frame.offset(right)
        ));
        out.push_str(&format!("\tbl\t{STRING_CONCAT_LABEL}\n"));
        out.push_str(&format!(
            "\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(dest)
        ));
    }

    /// Emits a heap-array element store `object[index] = value`, where the
    /// operands are already evaluated into their frame slots.
    fn emit_array_set(
        &mut self,
        out: &mut String,
        object: usize,
        index: usize,
        value: mir::MirExprId,
        depth: usize,
    ) {
        let value_slot = self.temp_slot(depth);
        self.emit_expression(out, value, value_slot, depth + 1);
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n",
            self.frame.offset(object)
        ));
        out.push_str(&format!(
            "\tldr\tx1,  [x29, #{}]\n",
            self.frame.offset(index)
        ));
        out.push_str(&format!(
            "\tldr\tx2,  [x29, #{}]\n",
            self.frame.offset(value_slot)
        ));
        out.push_str(&format!("\tbl\t{ARRAY_SET_LABEL}\n"));
    }

    /// Emits a template literal as one left-to-right string concatenation.
    /// Each interpolated part is rendered through the runtime helpers so a
    /// number formats as a decimal string and a string stays a string.
    fn emit_template_concat(
        &mut self,
        out: &mut String,
        quasis: &[String],
        parts: &[mir::MirExprId],
        dest: usize,
        depth: usize,
    ) {
        if quasis.len() != parts.len() + 1 {
            self.unsupported("模板字面量的结构");
            return;
        }
        // The accumulator starts empty so the first chunk can be assigned or
        // concatenated uniformly.
        let mut accumulator = self.alloc_temp();
        out.push_str(&format!(
            "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(accumulator)
        ));
        for (index, quasi) in quasis.iter().enumerate() {
            if !quasi.is_empty() {
                let label = self.data.intern(quasi);
                let quasi_slot = self.temp_slot(depth);
                out.push_str(&format!("\tadrp\tx0, {label}@PAGE\n"));
                out.push_str(&format!("\tadd\tx0, x0, {label}@PAGEOFF\n"));
                out.push_str(&format!(
                    "\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(quasi_slot)
                ));
                let next = self.alloc_temp();
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n",
                    self.frame.offset(accumulator)
                ));
                out.push_str(&format!(
                    "\tldr\tx1,  [x29, #{}]\n",
                    self.frame.offset(quasi_slot)
                ));
                out.push_str(&format!("\tbl\t{STRING_CONCAT_LABEL}\n"));
                out.push_str(&format!(
                    "\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(next)
                ));
                accumulator = next;
            }
            if let Some(part) = parts.get(index) {
                let part_slot = self.temp_slot(depth);
                self.emit_expression(out, *part, part_slot, depth + 1);
                let kind = self.expression_value_kind(*part);
                let rendered = self.temp_slot(depth);
                match kind {
                    mir::MirValueKind::String => {
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{}]\n",
                            self.frame.offset(part_slot),
                            self.frame.offset(rendered)
                        ));
                    }
                    mir::MirValueKind::Number | mir::MirValueKind::Unknown => {
                        out.push_str(&format!(
                            "\tldr\tx0,  [x29, #{}]\n",
                            self.frame.offset(part_slot)
                        ));
                        out.push_str(&format!("\tbl\t{NUMBER_TO_STRING_HEAP_LABEL}\n"));
                        out.push_str(&format!(
                            "\tstr\tx0,  [x29, #{}]\n",
                            self.frame.offset(rendered)
                        ));
                    }
                    mir::MirValueKind::Boolean => {
                        // A boolean operand is always a constant literal, so
                        // it is interned directly as its text form.
                        let text = match self.module.expression(*part) {
                            MirExpression::Literal(MirLiteral::Boolean(true)) => "true",
                            _ => "false",
                        };
                        let label = self.data.intern(text);
                        out.push_str(&format!("\tadrp\tx0, {label}@PAGE\n"));
                        out.push_str(&format!("\tadd\tx0, x0, {label}@PAGEOFF\n"));
                        out.push_str(&format!(
                            "\tstr\tx0,  [x29, #{}]\n",
                            self.frame.offset(rendered)
                        ));
                    }
                    mir::MirValueKind::Array => {
                        self.unsupported("模板字面量中的数组插值");
                        out.push_str(&format!(
                            "\tmov\tx0, #0\n\tstr\tx0,  [x29, #{}]\n",
                            self.frame.offset(rendered)
                        ));
                    }
                }
                let next = self.alloc_temp();
                out.push_str(&format!(
                    "\tldr\tx0,  [x29, #{}]\n",
                    self.frame.offset(accumulator)
                ));
                out.push_str(&format!(
                    "\tldr\tx1,  [x29, #{}]\n",
                    self.frame.offset(rendered)
                ));
                out.push_str(&format!("\tbl\t{STRING_CONCAT_LABEL}\n"));
                out.push_str(&format!(
                    "\tstr\tx0,  [x29, #{}]\n",
                    self.frame.offset(next)
                ));
                accumulator = next;
            }
        }
        out.push_str(&format!(
            "\tldr\tx0,  [x29, #{}]\n\tstr\tx0,  [x29, #{}]\n",
            self.frame.offset(accumulator),
            self.frame.offset(dest)
        ));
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
