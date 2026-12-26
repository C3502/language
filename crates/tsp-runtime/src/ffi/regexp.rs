//! C ABI for the pure-Rust regular-expression engine.

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::regexp;
use crate::ffi::{empty_bytes, input, into_bytes, OK};

fn encode_word(bytes: &mut Vec<u8>, value: i64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Executes a compiled-on-demand expression. The result is a little-endian
/// vector of `i64`: `[matched, start, end, group_count, start/end...]`.
/// An unmatched group is encoded as `-1, -1`.
///
/// # Safety
/// Input pointers must be readable for the supplied lengths and `out` must be
/// writable and released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_regexp_exec(
    pattern: *const u8,
    pattern_len: usize,
    flags: *const u8,
    flags_len: usize,
    text: *const u8,
    text_len: usize,
    start: usize,
    sticky: bool,
    out: *mut TspRtBytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let pattern = match unsafe { input(pattern, pattern_len) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let flags = match unsafe { input(flags, flags_len) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let text = match unsafe { input(text, text_len) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let (Ok(pattern), Ok(flags)) = (std::str::from_utf8(pattern), std::str::from_utf8(flags))
    else {
        return TspRtStatus::InvalidUtf8;
    };
    let text = String::from_utf8_lossy(text);
    let text = text.as_ref();
    let byte_start = text
        .char_indices()
        .scan(0usize, |units, (offset, ch)| {
            let current = *units;
            *units += ch.len_utf16();
            Some((current, offset))
        })
        .find(|(units, _)| *units == start)
        .map(|(_, offset)| offset)
        .or_else(|| (start == text.encode_utf16().count()).then_some(text.len()));
    let Some(byte_start) = byte_start else {
        return TspRtStatus::InvalidArgument;
    };
    let mut regex = match regexp::Regex::compile(pattern, flags) {
        Ok(regex) => regex,
        Err(_) => return TspRtStatus::InvalidArgument,
    };
    if sticky {
        regex.flags.sticky = true;
    }
    let mut bytes = Vec::with_capacity(40);
    match regex.exec(text, byte_start) {
        Some(matched) => {
            let to_units = |byte: usize| text[..byte].encode_utf16().count() as i64;
            encode_word(&mut bytes, 1);
            encode_word(&mut bytes, to_units(matched.start));
            encode_word(&mut bytes, to_units(matched.end));
            encode_word(&mut bytes, matched.groups.len() as i64);
            for group in matched.groups {
                let (a, b) = group.map_or((-1, -1), |(a, b)| (to_units(a), to_units(b)));
                encode_word(&mut bytes, a);
                encode_word(&mut bytes, b);
            }
        }
        None => {
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
        }
    }
    *output = into_bytes(bytes);
    OK
}

/// Escapes regex syntax in literal text.
///
/// # Safety
/// Input pointers must be valid and `out` writable for `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_regexp_escape(
    text: *const u8,
    text_len: usize,
    out: *mut TspRtBytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let bytes = match unsafe { input(text, text_len) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return TspRtStatus::InvalidUtf8;
    };
    *output = into_bytes(regexp::escape(text).into_bytes());
    OK
}
