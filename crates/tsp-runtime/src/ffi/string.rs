//! C ABI for UTF-16 string runtime operations.

use std::ptr;
use std::slice;

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::string::{self, StringError};

type Bytes = TspRtBytes;

fn empty() -> Bytes {
    Bytes {
        data: ptr::null_mut(),
        len: 0,
    }
}

fn owned(bytes: Vec<u8>) -> Bytes {
    if bytes.is_empty() {
        return empty();
    }
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    Bytes {
        data: Box::into_raw(boxed).cast::<u8>(),
        len,
    }
}

unsafe fn input<'a>(data: *const u8, len: usize) -> Result<&'a [u8], TspRtStatus> {
    if len == 0 {
        Ok(&[])
    } else if data.is_null() || len > isize::MAX as usize {
        Err(TspRtStatus::InvalidArgument)
    } else {
        Ok(unsafe { slice::from_raw_parts(data, len) })
    }
}

fn fail(status: &mut TspRtStatus, error: StringError) -> TspRtStatus {
    *status = match error {
        StringError::TooLarge => TspRtStatus::OutOfRange,
        StringError::InvalidNormalization => TspRtStatus::InvalidArgument,
    };
    TspRtStatus::Ok
}

unsafe fn run(
    value: *const u8,
    len: usize,
    result: Result<Vec<u8>, StringError>,
    out: *mut Bytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty();
    let value = match unsafe { input(value, len) } {
        Ok(value) => value,
        Err(status) => return status,
    };
    let encoded = match result {
        Ok(encoded) => encoded,
        Err(StringError::TooLarge) => return TspRtStatus::OutOfRange,
        Err(StringError::InvalidNormalization) => return TspRtStatus::InvalidArgument,
    };
    let _ = value;
    *output = owned(encoded);
    TspRtStatus::Ok
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_compare(
    left: *const u8,
    left_len: usize,
    right: *const u8,
    right_len: usize,
) -> i32 {
    let Ok(left) = (unsafe { input(left, left_len) }) else {
        return 0;
    };
    let Ok(right) = (unsafe { input(right, right_len) }) else {
        return 0;
    };
    match string::compare(left, right) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_repeat(
    value: *const u8,
    len: usize,
    count: i64,
    out: *mut Bytes,
) -> TspRtStatus {
    let Ok(source) = (unsafe { input(value, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    unsafe { run(value, len, string::repeat(source, count), out) }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_pad(
    value: *const u8,
    len: usize,
    fill: *const u8,
    fill_len: usize,
    target: i64,
    at_start: bool,
    out: *mut Bytes,
) -> TspRtStatus {
    let Ok(source) = (unsafe { input(value, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    let Ok(fill) = (unsafe { input(fill, fill_len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    unsafe { run(value, len, string::pad(source, fill, target, at_start), out) }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_replace(
    value: *const u8,
    len: usize,
    search: *const u8,
    search_len: usize,
    replacement: *const u8,
    replacement_len: usize,
    all: bool,
    out: *mut Bytes,
) -> TspRtStatus {
    let Ok(source) = (unsafe { input(value, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    let Ok(search) = (unsafe { input(search, search_len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    let Ok(replacement) = (unsafe { input(replacement, replacement_len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    unsafe {
        run(
            value,
            len,
            string::replace_all(source, search, replacement, all),
            out,
        )
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_normalize(
    value: *const u8,
    len: usize,
    form: u32,
    out: *mut Bytes,
) -> TspRtStatus {
    let Ok(source) = (unsafe { input(value, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    unsafe { run(value, len, string::normalize(source, form), out) }
}

/// Packs each split part as a little-endian `u32` byte length followed by
/// its canonical WTF-8 bytes. `limit < 0` means no limit; `has_separator ==
/// false` selects `split(undefined)`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_str_split(
    value: *const u8,
    len: usize,
    separator: *const u8,
    separator_len: usize,
    has_separator: bool,
    limit: i64,
    out: *mut Bytes,
) -> TspRtStatus {
    let Ok(source) = (unsafe { input(value, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    let separator = if has_separator {
        match unsafe { input(separator, separator_len) } {
            Ok(separator) => Some(separator),
            Err(status) => return status,
        }
    } else {
        None
    };
    let parts = string::split(source, separator, limit);
    let capacity = parts
        .iter()
        .map(|part| 4usize.saturating_add(part.len()))
        .sum();
    if capacity > isize::MAX as usize {
        return TspRtStatus::OutOfRange;
    }
    let mut packed = Vec::with_capacity(capacity);
    for part in parts {
        let Ok(length) = u32::try_from(part.len()) else {
            return TspRtStatus::OutOfRange;
        };
        packed.extend_from_slice(&length.to_le_bytes());
        packed.extend_from_slice(&part);
    }
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    unsafe { *out = owned(packed) };
    TspRtStatus::Ok
}

// Kept private to avoid leaking an unnecessary error conversion into the ABI.
#[allow(dead_code)]
fn _status(error: StringError) -> TspRtStatus {
    let mut status = TspRtStatus::Ok;
    fail(&mut status, error);
    status
}
