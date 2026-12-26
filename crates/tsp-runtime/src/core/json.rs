//! RFC 8259 JSON parsing and serialization for the native runtime.
//!
//! The C runtime translates `JsonValue` trees to and from the flat token
//! stream defined here; all grammar, escaping, and number formatting rules
//! live in this module so JavaScript and native behavior stay aligned.

mod format;
mod parse;

pub use format::stringify;
pub use parse::parse;

pub const TOKEN_NULL: u8 = 0;
pub const TOKEN_FALSE: u8 = 1;
pub const TOKEN_TRUE: u8 = 2;
pub const TOKEN_NUMBER: u8 = 3;
pub const TOKEN_STRING: u8 = 4;
pub const TOKEN_ARRAY_START: u8 = 5;
pub const TOKEN_ARRAY_END: u8 = 6;
pub const TOKEN_OBJECT_START: u8 = 7;
pub const TOKEN_OBJECT_END: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonError {
    pub message: &'static str,
    pub position: usize,
}

#[cfg(test)]
mod tests;
