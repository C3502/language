//! UTF-16 code-unit helpers shared by evaluator string operations.
//!
//! Rust strings are UTF-8 internally, so helpers convert at the boundary to
//! match the language contract that `length`, indexing, `indexOf`, `slice`,
//! and `split("")` operate on UTF-16 code units. Unpaired surrogate units have
//! no scalar representation in Rust; they are rendered as U+FFFD while still
//! counting as one code unit.

use std::char;

/// Returns the number of UTF-16 code units in `text`.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Returns the code unit at `index` as a one-unit string, or `None`.
pub fn utf16_code_unit_at(text: &str, index: usize) -> Option<String> {
    text.encode_utf16().nth(index).map(unit_to_string)
}

/// Finds the first occurrence of `needle` at or after `position` (code units).
pub fn utf16_index_of(haystack: &str, needle: &str, position: i64) -> Option<usize> {
    let haystack: Vec<u16> = haystack.encode_utf16().collect();
    let needle: Vec<u16> = needle.encode_utf16().collect();
    let start = if position < 0 {
        0
    } else {
        (position as usize).min(haystack.len())
    };
    if needle.is_empty() {
        return Some(start);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    (start..=haystack.len() - needle.len())
        .find(|&index| haystack[index..index + needle.len()] == needle[..])
}

/// Extracts `[start, end)` code units using JS-style negative bounds.
pub fn utf16_slice(text: &str, start: i64, end: Option<i64>) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let len = units.len() as i64;
    let resolve = |value: i64| -> usize {
        let normalized = if value < 0 { len + value } else { value };
        normalized.clamp(0, len) as usize
    };
    let start = resolve(start);
    let end = resolve(end.unwrap_or(len));
    if end <= start {
        return String::new();
    }
    from_utf16_units(&units[start..end])
}

/// Splits into individual UTF-16 code units, or an empty array for `""`.
pub fn utf16_units(text: &str) -> Vec<String> {
    text.encode_utf16().map(unit_to_string).collect()
}

/// Decodes a slice of UTF-16 units into a Rust string.
pub fn from_utf16_units(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|decoded| decoded.unwrap_or('\u{FFFD}'))
        .collect()
}

fn unit_to_string(unit: u16) -> String {
    char::decode_utf16(std::iter::once(unit))
        .next()
        .and_then(Result::ok)
        .unwrap_or('\u{FFFD}')
        .to_string()
}
