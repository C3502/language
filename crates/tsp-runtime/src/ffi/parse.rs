//! C ABI for strict numeric parsing.

use std::slice;

use crate::abi::TspRtStatus;
use crate::core::parse::{self, ParseError};

unsafe fn input<'a>(data: *const u8, len: usize) -> Result<&'a [u8], TspRtStatus> {
    if len == 0 {
        Ok(&[])
    } else if data.is_null() || len > isize::MAX as usize {
        Err(TspRtStatus::InvalidArgument)
    } else {
        Ok(unsafe { slice::from_raw_parts(data, len) })
    }
}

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
