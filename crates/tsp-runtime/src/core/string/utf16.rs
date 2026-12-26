//! Code-unit operations over canonical WTF-8. Slices may contain lone surrogates.

use super::{bytes, find, units};
use crate::core::wtf8;

pub fn utf16_len(text: &[u8]) -> usize {
    match std::str::from_utf8(text) {
        Ok(text) => text.encode_utf16().count(),
        Err(_) => units(text).len(),
    }
}

pub fn utf16_code_unit_at(text: &[u8], index: usize) -> Option<Vec<u8>> {
    let unit = match std::str::from_utf8(text) {
        Ok(text) => text.encode_utf16().nth(index),
        Err(_) => units(text).get(index).copied(),
    }?;
    Some(bytes(&[unit]))
}

pub fn utf16_index_of(text: &[u8], needle: &[u8], position: i64) -> Option<usize> {
    let text = units(text);
    let start = usize::try_from(position.max(0)).unwrap_or(usize::MAX);
    find(&text, &units(needle), start.min(text.len()))
}

pub fn utf16_slice(text: &[u8], start: i64, end: Option<i64>) -> Vec<u8> {
    let text = units(text);
    let len = text.len() as i64;
    let bound = |index: i64| if index < 0 { len + index } else { index }.clamp(0, len) as usize;
    let start = bound(start);
    let end = bound(end.unwrap_or(len)).max(start);
    utf16_to_wtf8(&text[start..end])
}

pub fn utf16_to_wtf8(units: &[u16]) -> Vec<u8> {
    wtf8::encode(&wtf8::from_utf16(units))
}
