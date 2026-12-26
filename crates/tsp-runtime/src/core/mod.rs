//! Dependency-free implementations of dynamic runtime operations.

pub mod date;
pub mod encoding;
pub mod float_fmt;
pub mod int_fmt;
pub mod json;
pub mod math;
pub mod parse;
pub mod process;
pub mod regexp;
pub mod string;
pub mod timer;
pub mod unicode;

mod bigint;
mod unicode_normalization_data;
pub(crate) mod wtf8;
