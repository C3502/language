//! Stable C ABI exported by `libtsp_runtime.a`.
//!
//! Functions validate pointers and arguments, never unwrap, and return owned
//! byte buffers that C releases with [`tsp_rt_free_bytes`].

use std::ptr;
use std::slice;

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::encoding::{self, Base64Alphabet, EncodingError};
use crate::core::float_fmt::{self, FloatFormatError};
use crate::core::math;
use crate::core::unicode;

mod date;
mod json;
mod parse;
mod process;
mod regexp;
mod string;
mod timer;

type Bytes = TspRtBytes;
const OK: TspRtStatus = TspRtStatus::Ok;

fn empty_bytes() -> Bytes {
    Bytes {
        data: ptr::null_mut(),
        len: 0,
    }
}

fn into_bytes(bytes: Vec<u8>) -> Bytes {
    if bytes.is_empty() {
        return empty_bytes();
    }
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    Bytes {
        data: Box::into_raw(boxed) as *mut u8,
        len,
    }
}

unsafe fn input<'a>(data: *const u8, len: usize) -> Result<&'a [u8], TspRtStatus> {
    if len == 0 {
        Ok(&[])
    } else if data.is_null() || len > isize::MAX as usize {
        Err(TspRtStatus::InvalidArgument)
    } else {
        // SAFETY: the caller of the C entry point promises a readable span.
        Ok(unsafe { slice::from_raw_parts(data, len) })
    }
}

fn finish_bytes(bytes: Vec<u8>, output: &mut Bytes) -> TspRtStatus {
    *output = into_bytes(bytes);
    OK
}

fn encoding_status(error: EncodingError) -> TspRtStatus {
    match error {
        EncodingError::InvalidBase64 => TspRtStatus::InvalidBase64,
        EncodingError::InvalidUtf8 => TspRtStatus::InvalidUtf8,
    }
}

fn float_status(error: FloatFormatError) -> TspRtStatus {
    match error {
        FloatFormatError::RadixOutOfRange
        | FloatFormatError::DigitsOutOfRange
        | FloatFormatError::PrecisionOutOfRange => TspRtStatus::OutOfRange,
    }
}

fn alphabet(value: u32) -> Base64Alphabet {
    if value == 1 {
        Base64Alphabet::UrlSafe
    } else {
        Base64Alphabet::Standard
    }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_encoding_base64_encode(
    bytes: *const u8,
    len: usize,
    alphabet_value: u32,
    out: *mut Bytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let input = match unsafe { input(bytes, len) } {
        Ok(input) => input,
        Err(status) => return status,
    };
    finish_bytes(
        encoding::base64_encode(input, alphabet(alphabet_value)),
        output,
    )
}

/// # Safety
/// `text` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_encoding_base64_decode(
    text: *const u8,
    len: usize,
    alphabet_value: u32,
    out: *mut Bytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let input = match unsafe { input(text, len) } {
        Ok(input) => input,
        Err(status) => return status,
    };
    match encoding::base64_decode(input, alphabet(alphabet_value)) {
        Ok(decoded) => finish_bytes(decoded, output),
        Err(error) => encoding_status(error),
    }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_encoding_utf8_decode(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let input = match unsafe { input(bytes, len) } {
        Ok(input) => input,
        Err(status) => return status,
    };
    match encoding::utf8_decode(input) {
        Ok(decoded) => finish_bytes(decoded, output),
        Err(error) => encoding_status(error),
    }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_encoding_utf8_encode(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let input = match unsafe { input(bytes, len) } {
        Ok(input) => input,
        Err(status) => return status,
    };
    finish_bytes(encoding::utf8_encode(input), output)
}

#[no_mangle]
pub extern "C" fn tsp_rt_math_pow(base: f64, exponent: f64) -> f64 {
    math::pow(base, exponent)
}

/// # Safety
/// `result` must be a writable `double` pointer.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_math_clamp_f64(
    value: f64,
    lower: f64,
    upper: f64,
    result: *mut f64,
) -> TspRtStatus {
    if result.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    match math::clamp(value, lower, upper) {
        Ok(value) => {
            // SAFETY: checked non-null above.
            unsafe { *result = value };
            OK
        }
        Err(math::MathError::ClampBounds) => TspRtStatus::OutOfRange,
    }
}

#[no_mangle]
pub extern "C" fn tsp_rt_math_minimum(left: f64, right: f64) -> f64 {
    math::minimum(left, right)
}

#[no_mangle]
pub extern "C" fn tsp_rt_math_maximum(left: f64, right: f64) -> f64 {
    math::maximum(left, right)
}

#[no_mangle]
pub extern "C" fn tsp_rt_math_sign(value: f64) -> f64 {
    math::sign(value)
}

/// # Safety
/// `values` must point to `count` readable doubles; `result` must be writable.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_math_sum_precise(
    values: *const f64,
    count: usize,
    result: *mut f64,
) -> TspRtStatus {
    if result.is_null()
        || (count != 0 && values.is_null())
        || count > (isize::MAX as usize) / std::mem::size_of::<f64>()
    {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: null/zero cases were validated above.
    let values = if count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(values, count) }
    };
    // SAFETY: checked non-null above.
    unsafe { *result = math::sum_precise(values) };
    OK
}

type UnicodeOperation = fn(&[u8]) -> Vec<u8>;

unsafe fn unicode_output(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
    operation: UnicodeOperation,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    let input = match unsafe { input(bytes, len) } {
        Ok(input) => input,
        Err(status) => return status,
    };
    finish_bytes(operation(input), output)
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_to_upper(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::to_uppercase) }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_to_lower(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::to_lowercase) }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_trim(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::trim) }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_trim_start(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::trim_start) }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_trim_end(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::trim_end) }
}

/// # Safety
/// `bytes` must point to `len` readable bytes when `len != 0`; `out` must be
/// writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_unicode_to_well_formed(
    bytes: *const u8,
    len: usize,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe { unicode_output(bytes, len, out, unicode::to_well_formed) }
}

#[no_mangle]
pub extern "C" fn tsp_rt_float_min_value() -> f64 {
    float_fmt::MIN_VALUE
}

unsafe fn float_output<F>(out: *mut Bytes, operation: F) -> TspRtStatus
where
    F: FnOnce() -> Result<String, FloatFormatError>,
{
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    // SAFETY: checked non-null above.
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    match operation() {
        Ok(text) => finish_bytes(text.into_bytes(), output),
        Err(error) => float_status(error),
    }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_to_string(value: f64, out: *mut Bytes) -> TspRtStatus {
    unsafe { float_output(out, || Ok(float_fmt::to_string(value))) }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_to_radix(
    value: f64,
    radix: i32,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe {
        float_output(out, || {
            if !(2..=36).contains(&radix) {
                Err(FloatFormatError::RadixOutOfRange)
            } else {
                float_fmt::to_string_radix(value, radix as u32)
            }
        })
    }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_to_fixed(
    value: f64,
    digits: i32,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe {
        float_output(out, || {
            if !(0..=100).contains(&digits) {
                Err(FloatFormatError::DigitsOutOfRange)
            } else {
                float_fmt::to_fixed(value, digits as u32)
            }
        })
    }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_to_exponential(
    value: f64,
    fraction_digits: i32,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe {
        float_output(out, || {
            if fraction_digits == -1 {
                float_fmt::to_exponential(value, None)
            } else if (0..=100).contains(&fraction_digits) {
                float_fmt::to_exponential(value, Some(fraction_digits as u32))
            } else {
                Err(FloatFormatError::DigitsOutOfRange)
            }
        })
    }
}

/// # Safety
/// `out` must be writable and later released with `tsp_rt_free_bytes`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_float_to_precision(
    value: f64,
    precision: i32,
    out: *mut Bytes,
) -> TspRtStatus {
    unsafe {
        float_output(out, || {
            if precision == -1 {
                float_fmt::to_precision(value, None)
            } else if (1..=100).contains(&precision) {
                float_fmt::to_precision(value, Some(precision as u32))
            } else {
                Err(FloatFormatError::PrecisionOutOfRange)
            }
        })
    }
}

/// # Safety
/// `data`/`len` must be a buffer previously returned by a `tsp_rt_*` function.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_free_bytes(data: *mut u8, len: usize) {
    if data.is_null() || len == 0 {
        return;
    }
    let slice = ptr::slice_from_raw_parts_mut(data, len);
    // SAFETY: ownership came from `Box<[u8]>` produced by `into_bytes`.
    unsafe { drop(Box::from_raw(slice)) };
}

#[cfg(test)]
mod tests;
