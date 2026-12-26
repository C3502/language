//! C ABI for strict numeric parsing.

use crate::abi::TspRtStatus;
use crate::core::int_fmt;
use crate::core::parse::{self, ParseError};

use super::{empty_bytes, finish_bytes, input, Bytes};

fn status(error: ParseError) -> TspRtStatus {
    match error {
        ParseError::InvalidRadix => TspRtStatus::InvalidArgument,
        ParseError::Empty | ParseError::InvalidText | ParseError::Overflow => {
            TspRtStatus::OutOfRange
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_int_parse(
    text: *const u8,
    len: usize,
    radix: i64,
    out: *mut i64,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let Ok(text) = (unsafe { input(text, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    match parse::int(text, radix) {
        Ok(value) => {
            unsafe { *out = value };
            TspRtStatus::Ok
        }
        Err(error) => status(error),
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_parse(
    text: *const u8,
    len: usize,
    out: *mut f64,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let Ok(text) = (unsafe { input(text, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    match parse::float(text) {
        Ok(value) => {
            unsafe { *out = value };
            TspRtStatus::Ok
        }
        Err(error) => status(error),
    }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_int_to_radix(
    value: i64,
    radix: i64,
    out: *mut Bytes,
) -> TspRtStatus {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return TspRtStatus::InvalidArgument;
    };
    *out = empty_bytes();
    match int_fmt::to_string_radix(value, radix) {
        Some(text) => finish_bytes(text.into_bytes(), out),
        None => TspRtStatus::OutOfRange,
    }
}
