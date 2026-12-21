//! Unicode normalization runtime helpers and data tables.
//!
//! The LLVM IR file contains the generated decomposition, combining-class,
//! and composition tables plus the `@tsp_string_normalize` entry point used
//! by `String.normalize`.

pub(crate) fn stdlib_unicode_norm_ir() -> &'static str {
    include_str!("runtime_unicode_norm.ll")
}
