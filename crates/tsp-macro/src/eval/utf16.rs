//! UTF-8 adapters for the runtime's WTF-8 code-unit operations.
//! The evaluator's Rust `String` represents isolated surrogates with U+FFFD.

use tsp_runtime::core::{encoding, string};

pub(super) fn scalar_string(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|error| {
        String::from_utf8(encoding::utf8_encode(error.as_bytes())).expect("well-formed UTF-8")
    })
}

pub fn utf16_len(text: &str) -> usize {
    string::utf16_len(text.as_bytes())
}

pub fn utf16_code_unit_at(text: &str, index: usize) -> Option<String> {
    string::utf16_code_unit_at(text.as_bytes(), index).map(scalar_string)
}

pub fn utf16_index_of(text: &str, needle: &str, position: i64) -> Option<usize> {
    string::utf16_index_of(text.as_bytes(), needle.as_bytes(), position)
}

pub fn utf16_slice(text: &str, start: i64, end: Option<i64>) -> String {
    scalar_string(string::utf16_slice(text.as_bytes(), start, end))
}

pub fn utf16_units(text: &str) -> Vec<String> {
    string::split(text.as_bytes(), Some(b""), -1)
        .into_iter()
        .map(scalar_string)
        .collect()
}

pub fn from_utf16_units(units: &[u16]) -> String {
    scalar_string(string::utf16_to_wtf8(units))
}
