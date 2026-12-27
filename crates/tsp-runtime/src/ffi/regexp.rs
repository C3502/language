//! C ABI for the pure-Rust regular-expression engine.

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::regexp;
use crate::ffi::{empty_bytes, input, into_bytes, OK};

fn encode_word(bytes: &mut Vec<u8>, value: i64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Executes a compiled-on-demand expression. The result is a little-endian
/// vector of `i64`: `[matched, start, end, group_count, start/end..., next_index]`.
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
    let pattern_units = regexp::wtf8::to_utf16(pattern);
    let flags_units = regexp::wtf8::to_utf16(flags);
    let text_units = regexp::wtf8::to_utf16(text);
    let mut regex = match regexp::Regex::compile_units(&pattern_units, &flags_units) {
        Ok(regex) => regex,
        Err(_) => return TspRtStatus::InvalidArgument,
    };
    if sticky {
        regex.flags.sticky = true;
    }
    let mut bytes = Vec::with_capacity(48);
    match regex.exec_utf16(&text_units, start) {
        Some(matched) => {
            encode_word(&mut bytes, 1);
            encode_word(&mut bytes, matched.start as i64);
            encode_word(&mut bytes, matched.end as i64);
            encode_word(&mut bytes, matched.groups.len() as i64);
            for group in matched.groups {
                let (a, b) = group.map_or((-1, -1), |(a, b)| (a as i64, b as i64));
                encode_word(&mut bytes, a);
                encode_word(&mut bytes, b);
            }
            encode_word(&mut bytes, matched.next_index as i64);
        }
        None => {
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, 0);
            encode_word(&mut bytes, start as i64);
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
    let units = regexp::wtf8::to_utf16(bytes);
    let escaped = regexp::escape_units(&units);
    let encoded = crate::core::wtf8::encode(&crate::core::wtf8::from_utf16(&escaped));
    *output = into_bytes(encoded);
    OK
}

/// Returns the canonical ECMAScript RegExp `source` spelling.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_regexp_source(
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
    let units = regexp::wtf8::to_utf16(bytes);
    let escaped = regexp::escape_pattern_units(&units);
    let encoded = crate::core::wtf8::encode(&crate::core::wtf8::from_utf16(&escaped));
    *output = into_bytes(encoded);
    OK
}
