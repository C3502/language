//! AArch64 (Apple silicon) target description for the native backend.
//!
//! This module is the single source of truth for the target's calling
//! convention: which registers carry arguments and results, which registers
//! are callee-saved, and how stack frames are laid out. The emitter in
//! `emit.rs` consumes these constants instead of hard-coding them.

/// Apple silicon uses the ARM64 ABI: integer/pointer arguments in `x0`-`x7`
/// (or `w0`-`w7` for 32-bit values), floating-point arguments in `d0`-`d7`.
pub const ARGUMENT_REGISTERS: [&str; 8] = ["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"];

/// Result registers: the first integer result is returned in `x0`.
pub const RESULT_REGISTER: &str = "x0";

/// Callee-saved registers. The emitter must preserve these across calls.
pub const CALLEE_SAVED_REGISTERS: [&str; 10] = [
    "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28",
];

/// The frame pointer register.
pub const FRAME_POINTER: &str = "x29";

/// The link register holds the return address.
pub const LINK_REGISTER: &str = "x30";

/// The stack pointer register.
pub const STACK_POINTER: &str = "x31";

/// The zero register: reads as zero, writes are discarded.
pub const ZERO_REGISTER: &str = "xzr";

/// The AArch64 ABI requires 16-byte stack alignment at all times.
pub const STACK_ALIGN: usize = 16;

/// The Apple silicon Mach-O ABI reserves no red zone for leaf functions:
/// the lowest 128 bytes below the stack pointer may be clobbered by signal
/// handlers, so the emitter always maintains 16-byte alignment explicitly.
pub const RED_ZONE_SIZE: usize = 0;

/// Number of argument registers available for integer arguments.
pub const NUM_ARGUMENT_REGISTERS: usize = 8;

/// Number of argument registers available for floating-point arguments.
pub const NUM_FLOAT_ARGUMENT_REGISTERS: usize = 8;

/// The first callee-saved register, used for spilling arguments.
pub const FIRST_CALLEE_SAVED: &str = "x19";

/// Returns the register name for the nth integer argument register.
pub fn argument_register(index: usize) -> String {
    format!("x{}", index)
}

/// Returns the register name for the nth callee-saved register, used for
/// spilling.
pub fn callee_saved_register(index: usize) -> String {
    format!("x{}", 19 + index)
}

/// Returns the AArch64 instruction that zeroes a register (the emitter uses
/// this instead of writing a literal `mov #0` because Apple silicon discourages
/// zero immediates in some encodings and `mov` with an immediate is a
/// pseudo-instruction the assembler expands).
pub fn zero_register() -> String {
    "xzr".to_owned()
}

/// Bytes reserved above the stack pointer for the outgoing argument save area.
///
/// AArch64 has no red zone below the stack pointer on the Apple silicon
/// ABI, so a call frame keeps the outgoing arguments in a dedicated area that
/// the caller fills before transferring control.
pub const ARGUMENT_SAVE_AREA: usize = 0;
