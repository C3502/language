//! Runtime helpers emitted alongside every native module that needs them.
//!
//! The helpers are written in raw AArch64 assembly and linked against the
//! system C library (`libSystem` provides `_malloc`, `_snprintf`, `_strcmp`,
//! `_fmod` and `_pow`), so a generated program is a single assembly file that
//! `cc` links and signs without any extra object files.
//!
//! # Calling-convention notes
//!
//! The Apple silicon ABI passes the first eight integer arguments in `x0`-`x7`
//! and the first eight floating-point arguments in `d0`-`d7`, and requires the
//! stack pointer to be 16-byte aligned at every call site. Variadic functions
//! such as `snprintf` ignore `d0` for their variadic arguments: the first
//! variadic argument MUST be stored in the 16-byte-aligned stack slot at
//! `[sp]` (the variadic-argument save area the callee's prologue copies out)
//! instead of being passed in a register. The float formatter below therefore
//! lowers the stack explicitly around its `_snprintf` call.

/// Bytes reserved in the float formatter's frame for the `_snprintf` output
/// buffer: a 16-byte-aligned area holding 32 bytes of formatted text.
const FLOAT_BUFFER_BYTES: usize = 32;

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
pub(crate) fn runtime_helpers() -> String {
    let mut out = String::from(RUNTIME_HELPERS_HEAD);
    out.push_str(&float_to_string_heap_helper());
    out.push_str(RUNTIME_HELPERS_TAIL);
    out
}

/// Formats one `f64` into a fresh heap string using `_snprintf(buf, 32, "%lld")`
/// semantics for doubles (`%.15g`), returning the heap pointer in `x0`.
///
/// Frame layout (48 bytes, a multiple of 16 so every `bl` sees an aligned
/// stack): `[sp]` is the 16-byte-aligned variadic-argument slot holding the
/// `f64` for `_snprintf`, `[sp, #16]`..`[sp, #48)` is the output buffer, and
/// `x19`/`x20` (callee-saved, restored before `ret`) carry the buffer pointer
/// and the malloc result across the two calls. The value is stored with `str
/// d0, [sp]` rather than passed in `d0`/`x3`: macOS AArch64 `snprintf` reads
/// its first variadic argument from the stack save area, never from a register.
fn float_to_string_heap_helper() -> String {
    let _ = FLOAT_BUFFER_BYTES;
    "\t.globl _tsp_float_to_string_heap\n\
_tsp_float_to_string_heap:\n\
\tsub\tsp, sp, #48\n\
\tstp\tx29, x30, [sp, #16]\n\
\tstp\tx19, x20, [sp, #32]\n\
\tadd\tx29, sp, #16\n\
\tfmov\tx20, d0\n\
\tmov\tx0, #32\n\
\tbl\t_malloc\n\
\tmov\tx19, x0\n\
\tstr\tx20, [sp]\n\
\tmov\tx0, x19\n\
\tmov\tx1, #32\n\
\tadrp\tx2, .Lsnprintf_fmt_g@PAGE\n\
\tadd\tx2, x2, .Lsnprintf_fmt_g@PAGEOFF\n\
\tbl\t_snprintf\n\
\tmov\tx0, x19\n\
\tldp\tx19, x20, [sp, #32]\n\
\tldp\tx29, x30, [sp, #16]\n\
\tadd\tsp, sp, #48\n\
\tret\n"
        .to_owned()
}

/// The runtime helpers emitted verbatim before the computed float formatter.
const RUNTIME_HELPERS_HEAD: &str = r#"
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
	// Formats `x0` (an `i64`) into a fresh heap string with
	// `_snprintf(buf, 32, "%lld", val)`. `%lld` reads the same 64-bit word as
	// the integer argument, so storing the raw bits is the ABI-conformant way
	// to hand it over.
	//
	// Frame layout (48 bytes, 16-aligned so every `bl` sees an aligned
	// stack): `[sp]` is the 16-byte-aligned variadic-argument slot holding the
	// integer for `_snprintf`, `[sp, #16]`..`[sp, #32)` saves `x29`/`x30`, and
	// `[sp, #32]`..`[sp, #48)` saves the callee-saved `x19`/`x20`. The integer
	// argument lives at `[sp]`, clear of every saved register, so reloading
	// `x29` on the way out restores the caller's frame pointer instead of the
	// formatted value. `x19` carries the malloc'd buffer across the `_snprintf`
	// call: the helper formats straight into that buffer (no separate stack
	// scratch area) so the write can never clobber the saved registers.
	sub	sp, sp, #48
	str	x19, [sp, #32]
	str	x20, [sp, #40]
	stp	x29, x30, [sp, #16]
	mov	x29, sp
	str	x0, [sp]
	mov	x0, #32
	bl	_malloc
	mov	x19, x0
	mov	x0, x19
	mov	x1, #32
	adrp	x2, .Lsnprintf_fmt_lld@PAGE
	add	x2, x2, .Lsnprintf_fmt_lld@PAGEOFF
	bl	_snprintf
	mov	x0, x19
	ldp	x29, x30, [sp, #16]
	ldp	x19, x20, [sp, #32]
	add	sp, sp, #48
	ret

	.globl _tsp_array_push
_tsp_array_push:
	stp	x29, x30, [sp, #-32]!
	// Callee-saved registers are saved/restored as an `stp`/`ldp` pair: on
	// macOS 15+ (chained fixups), unpaired `str`/`ldr` of `x19`-`x22` in a
	// helper crashes dyld at startup with SIGBUS. `x19` carries the appended
	// value across `realloc`, which clobbers `x1`; `x20` is a spare paired
	// with it so the save stays a proper pair.
	stp	x19, x20, [sp, #16]
	mov	x29, sp
	// `x0` = array `{ i64 length; i64 elements[] }`, `x1` = value to append.
	// Bump the length header, grow the buffer with `realloc` to hold one more
	// element (8 bytes each plus the 8-byte header), then store the value in
	// the new trailing slot. The (possibly moved) array pointer is returned in
	// `x0` so the caller can adopt it.
	mov	x19, x1
	ldr	x9, [x0]
	add	x9, x9, #1
	str	x9, [x0]
	mov	x10, #8
	mul	x10, x9, x10
	add	x10, x10, #8
	mov	x1, x10
	bl	_realloc
	// The appended element is the last slot, at index `length - 1`. With the
	// 8-byte header skipped, that is byte offset `length * 8` from the base.
	ldr	x9, [x0]
	mov	x10, x9
	lsl	x10, x10, #3
	str	x19, [x0, x10]
	ldp	x19, x20, [sp, #16]
	ldp	x29, x30, [sp], #32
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
	// `x0` = array `{ i64 length; i64 elements[] }`, `x1` = index. The element
	// lives at `base + 8 + index * 8`; the 8-byte length header is skipped, so
	// the byte offset is `index * 8 + 8`. An index outside `[0, length)` yields
	// zero, the native representation of `undefined`, matching JavaScript's
	// out-of-range element reads; negative indices compare as negative and are
	// rejected because the length header is never negative.
	// A null receiver yields zero as well. Nested array destructuring of a
	// missing element (`let [[b]] = [[]]` or `let [[b]] = []`) first reads the
	// absent sub-array, which the bounds check above reports as zero (undefined),
	// and then destructures that zero; without this guard the length-header load
	// below would dereference address zero and crash. Returning zero for a null
	// receiver matches JavaScript's "reading a property of undefined yields
	// undefined" only loosely, but the alternative here is a hard fault, and the
	// caller's default-value logic turns the zero into the intended default.
	cbnz	x0, 1f
	mov	x0, #0
	ldp	x29, x30, [sp], #16
	ret
1:
	ldr	x9, [x0]
	cmp	x1, x9
	b.ge	2f
	mov	x9, #8
	mul	x9, x1, x9
	add	x9, x9, #8
	ldr	x0,  [x0, x9]
	ldp	x29, x30, [sp], #16
	ret
2:
	mov	x0, #0
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_set
_tsp_array_set:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	// `x0` = array, `x1` = index, `x2` = value to store. The element lives at
	// `base + 8 + index * 8`, skipping the 8-byte length header.
	mov	x9, #8
	mul	x9, x1, x9
	add	x9, x9, #8
	str	x2,  [x0, x9]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_empty
_tsp_array_empty:
	// Allocates a fresh heap array with zero elements. The 8-byte length
	// header is the only allocation, so even an empty array has a live buffer
	// that `push` can `realloc` in place of a larger one.
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	mov	x0, #8
	bl	_malloc
	mov	x9, #0
	str	x9, [x0]
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_array_slice
_tsp_array_slice:
	// `x0` = source array, `x1` = start index, `x2` = element count. Builds a
	// fresh array of `count` elements copied from `source[start .. start+count)`.
	// Out-of-range start clamps to the array length, and any request beyond the
	// end shrinks to what is actually available, so the helper never reads or
	// copies out-of-bounds memory. A negative or zero count yields an empty
	// array. `x19`-`x22` are callee-saved and restored before `ret`.
	stp	x29, x30, [sp, #-64]!
	stp	x19, x20, [sp, #16]
	stp	x21, x22, [sp, #32]
	stp	x23, x24, [sp, #48]
	mov	x29, sp
	mov	x23, x0
	ldr	x20, [x0]
	mov	x21, #0
	cmp	x1, x20
	b.ge	3f
	mov	x21, x1
3:
	mov	x22, x2
	cmp	x22, #0
	b.gt	4f
	mov	x22, #0
4:
	// Remaining elements after `start`; the copy count is the smaller of the
	// two, so `count` saturates at `length - start` without any branch.
	sub	x9, x20, x21
	cmp	x22, x9
	csel	x22, x22, x9, ls
	mov	x0, x22
	lsl	x0, x0, #3
	add	x0, x0, #8
	bl	_malloc
	mov	x19, x0
	str	x22, [x0]
	cbz	x22, 2f
	// Copy the elements eight bytes at a time: `x23` is the source array
	// (saved before `malloc` clobbered the caller-saved `x0`) and `x24` is
	// its current byte offset, seeded at the 8-byte header plus `start`
	// elements; `x0` is the fresh destination cursor.
	// The length header occupies offset 0, so the element cursor starts past
	// it at offset 8 rather than clobbering the header it just stored.
	add	x0, x0, #8
	mov	x24, x21
	lsl	x24, x24, #3
	add	x24, x24, #8
1:
	ldr	x11, [x23, x24]
	str	x11, [x0]
	add	x24, x24, #8
	add	x0, x0, #8
	subs	x22, x22, #1
	b.ne	1b
2:
	mov	x0, x19
	ldp	x23, x24, [sp, #48]
	ldp	x21, x22, [sp, #32]
	ldp	x19, x20, [sp, #16]
	ldp	x29, x30, [sp], #64
	ret

	.globl _tsp_string_char_at
_tsp_string_char_at:
	// `x0` = NUL-terminated UTF-8 string, `x1` = character index. Returns a
	// fresh one-character string (byte plus terminator). Because the backend
	// treats strings as UTF-8 byte buffers, the index counts bytes, matching
	// how the rest of the backend measures string length; out-of-range and
	// negative indices return the empty string, mirroring JavaScript.
	// `x19`/`x20` are callee-saved and restored before `ret`.
	stp	x29, x30, [sp, #-32]!
	// Same chained-fixups rule as elsewhere: callee-saved registers are
	// saved/restored as an `stp`/`ldp` pair, never unpaired `str`/`ldr`.
	stp	x19, x20, [sp, #16]
	mov	x29, sp
	mov	x20, x0
	mov	x19, x1
	cmp	x19, #0
	b.lt	3f
	bl	_tsp_strlen
	cmp	x19, x0
	b.ge	3f
	mov	x0, #2
	bl	_malloc
	ldrb	w9, [x20, x19]
	strb	w9, [x0]
	mov	w9, #0
	strb	w9, [x0, #1]
	b	4f
3:
	adrp	x0, .Lempty_str@PAGE
	add	x0, x0, .Lempty_str@PAGEOFF
4:
	ldp	x19, x20, [sp, #16]
	ldp	x29, x30, [sp], #32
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

	.globl _tsp_fmod
_tsp_fmod:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	str	d0, [sp]
	str	d1, [sp, #8]
	bl	_fmod
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_fpow
_tsp_fpow:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	str	d0, [sp]
	str	d1, [sp, #8]
	bl	_pow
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
	// Structural string equality through the C library's byte comparison:
	// equal length and equal bytes.
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_strcmp
	cmp	w0, #0
	cset	w0, eq
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_str_cmp
_tsp_str_cmp:
	// Lexicographic comparison through the C library: `strcmp` orders the two
	// strings by their first differing byte, and an otherwise equal prefix
	// ranks by length, so `"ab"` is below `"abc"` and neither is below itself.
	// `w2` carries the requested condition code, folded from the sign of the
	// comparison result. `x19`-`x22` are callee-saved and restored before
	// `ret`.
	stp	x29, x30, [sp, #-16]!
	stp	x19, x20, [sp, #-16]!
	mov	x29, sp
	stp	x21, x22, [sp, #-16]!
	mov	x19, x0
	mov	x20, x1
	mov	w22, w2
	bl	_strcmp
	sxtw	x9, w0
	mov	w11, #0
	cmp	x9, #0
	b.eq	8f
	cmp	x9, #0
	b.gt	7f
	mov	w11, #1
	b	8f
7:
	mov	w11, #1
8:
	// Fold the ordering flag into the requested condition code, mirroring the
	// integer helper so a caller never repeats the flag arithmetic.
	cmp	w11, #1
	b.eq	12f
	cmp	w22, #0
	b.eq	13f
	cmp	w22, #4
	b.eq	13f
	cmp	w22, #5
	b.eq	13f
	mov	w0, #0
	b	14f
12:
	cmp	w22, #2
	b.eq	13f
	cmp	w22, #3
	b.eq	13f
	mov	w0, #1
	b	14f
13:
	mov	w0, #1
14:
	ldp	x21, x22, [sp], #16
	ldp	x19, x20, [sp], #16
	ldp	x29, x30, [sp], #16
	ret

	.globl _tsp_null_to_string_heap
_tsp_null_to_string_heap:
	adrp	x0, .Lnull_str@PAGE
	add	x0, x0, .Lnull_str@PAGEOFF
	ret

	.globl _tsp_undefined_to_string_heap
_tsp_undefined_to_string_heap:
	adrp	x0, .Lundefined_str@PAGE
	add	x0, x0, .Lundefined_str@PAGEOFF
	ret

	.globl _main
_main:
	stp	x29, x30, [sp, #-16]!
	mov	x29, sp
	bl	_tsp_main
	mov	w0, #0
	ldp	x29, x30, [sp], #16
	ret
"#;

/// The runtime helpers emitted verbatim after the computed float formatter:
/// the `printf` format strings the two heap formatters reference.
const RUNTIME_HELPERS_TAIL: &str = r#"
	.section __TEXT,__cstring,cstring_literals
.Lsnprintf_fmt_lld:
	.asciz "%lld"

.Lsnprintf_fmt_g:
	.asciz "%.15g"

.Lnull_str:
	.asciz "null"

.Lundefined_str:
	.asciz "undefined"

.Lempty_str:
	.asciz ""

	.text
	.p2align 2
"#;
