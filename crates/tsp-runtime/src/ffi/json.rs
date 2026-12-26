//! C ABI for RFC 8259 JSON parsing and serialization.

use std::ptr;

use super::{input, into_bytes};
use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::json::{self, JsonError};

/// Outcome of a JSON FFI call: either owned bytes or a static error message.
#[repr(C)]
pub struct TspRtJsonOutcome {
    pub bytes: TspRtBytes,
    pub error: *const u8,
    pub error_len: usize,
    pub error_position: usize,
}

fn empty() -> TspRtJsonOutcome {
    TspRtJsonOutcome {
        bytes: TspRtBytes {
            data: ptr::null_mut(),
            len: 0,
        },
        error: ptr::null(),
        error_len: 0,
        error_position: 0,
    }
}

fn failure(error: JsonError) -> TspRtJsonOutcome {
    TspRtJsonOutcome {
        bytes: TspRtBytes {
            data: ptr::null_mut(),
            len: 0,
        },
        error: error.message.as_ptr(),
        error_len: error.message.len(),
        error_position: error.position,
    }
}

fn success(bytes: Vec<u8>) -> TspRtJsonOutcome {
    let mut outcome = empty();
    outcome.bytes = into_bytes(bytes);
    outcome
}

/// # Safety
/// `text` must point to `len` readable bytes; `out` must be writable and
/// released with `tsp_rt_free_bytes(out.bytes)` on success.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_json_parse(
    text: *const u8,
    len: usize,
    out: *mut TspRtJsonOutcome,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty();
    let Ok(text) = (unsafe { input(text, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    match json::parse(text) {
        Ok(tokens) => {
            *output = success(tokens);
            TspRtStatus::Ok
        }
        Err(error) => {
            *output = failure(error);
            TspRtStatus::InvalidArgument
        }
    }
}

/// # Safety
/// `tokens` must point to `len` readable bytes; `out` must be writable and
/// released with `tsp_rt_free_bytes(out.bytes)` on success.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_json_stringify(
    tokens: *const u8,
    len: usize,
    indent: u32,
    out: *mut TspRtJsonOutcome,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty();
    let Ok(tokens) = (unsafe { input(tokens, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    match json::stringify(tokens, indent as usize) {
        Ok(text) => {
            *output = success(text);
            TspRtStatus::Ok
        }
        Err(error) => {
            *output = failure(error);
            TspRtStatus::InvalidArgument
        }
    }
}
