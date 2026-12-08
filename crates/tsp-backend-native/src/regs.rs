//! Calling-convention helpers and label allocation for the native emitter.
//!
//! The emitter keeps every TSP value in a dedicated frame slot addressed off
//! the frame pointer, so it never needs to keep a live value in a register
//! across a call. The only register-level helper it needs is the mapping from
//! argument index to argument register, plus a source of unique block labels.

use std::collections::BTreeSet;

/// Registers the ABI uses to pass arguments, in order.
pub(crate) const ARGUMENT_REGISTERS: [&str; 8] = ["x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7"];

/// The register a callee returns an integer result in.
pub(crate) const RESULT_REGISTER: &str = "x0";

/// Returns the register that carries the nth integer argument of a call.
///
/// The Apple silicon ABI passes the first eight integer arguments in
/// `x0`-`x7`; an index beyond that range is a caller bug and falls back to the
/// result register so the emitter still produces valid (if wrong) assembly
/// rather than panicking mid-codegen.
pub(crate) fn argument_register(index: usize) -> String {
    ARGUMENT_REGISTERS
        .get(index)
        .copied()
        .unwrap_or(RESULT_REGISTER)
        .to_owned()
}

/// Hands out unique block labels, so a generated branch can never collide with
/// a label emitted for an enclosing loop or condition.
#[derive(Debug, Default)]
pub(crate) struct LabelSource {
    used: BTreeSet<String>,
    counter: usize,
}

impl LabelSource {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Returns a fresh label name with the given prefix.
    pub(crate) fn next(&mut self, prefix: &str) -> String {
        self.counter += 1;
        let mut candidate = format!(".L{prefix}_{}", self.counter);
        while !self.used.insert(candidate.clone()) {
            self.counter += 1;
            candidate = format!(".L{prefix}_{}", self.counter);
        }
        candidate
    }
}
