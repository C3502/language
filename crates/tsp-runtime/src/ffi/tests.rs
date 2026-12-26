use std::ptr;

use super::process::tsp_rt_process_env;
use super::string::{tsp_rt_str_repeat, tsp_rt_str_split};
use super::*;

fn decode(bytes: TspRtBytes) -> Vec<u8> {
    if bytes.data.is_null() {
        return Vec::new();
    }
    // SAFETY: the FFI contract guarantees `data` is readable for `len` bytes.
    let value = unsafe { slice::from_raw_parts(bytes.data, bytes.len).to_vec() };
    unsafe { tsp_rt_free_bytes(bytes.data, bytes.len) };
    value
}

#[test]
fn base64_ffi_validates_outputs_and_inputs() {
    let mut bytes = TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    // SAFETY: all pointers are valid for the duration of each call.
    assert_eq!(
        unsafe { tsp_rt_encoding_base64_encode(ptr::null(), 1, 0, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_encoding_base64_encode(ptr::null(), 1, 0, &mut bytes) },
        TspRtStatus::InvalidArgument
    );
    assert!(bytes.data.is_null());

    let input = b"hello";
    // SAFETY: `input` is readable and `bytes` is writable.
    let status =
        unsafe { tsp_rt_encoding_base64_encode(input.as_ptr(), input.len(), 0, &mut bytes) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(decode(bytes), b"aGVsbG8=");

    let invalid = b"aGVsbG8";
    // SAFETY: `invalid` is readable and `bytes` is writable.
    let status =
        unsafe { tsp_rt_encoding_base64_decode(invalid.as_ptr(), invalid.len(), 0, &mut bytes) };
    assert_eq!(status, TspRtStatus::InvalidBase64);
    assert!(bytes.data.is_null());
}

#[test]
fn string_float_process_ffi_reject_invalid_spans_before_work() {
    let mut bytes = TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { tsp_rt_str_repeat(b"a".as_ptr(), 1, 2, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_str_split(b"a".as_ptr(), 1, ptr::null(), 0, false, -1, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_float_to_string(1.0, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_process_env(ptr::null(), isize::MAX as usize + 1, &mut bytes) },
        TspRtStatus::InvalidArgument
    );
}

#[test]
fn utf8_decode_strips_bom_and_rejects_invalid_text() {
    let mut output = TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    let input = [0xEF, 0xBB, 0xBF, b'o', b'k'];
    // SAFETY: `input` is readable and `output` is writable.
    let status = unsafe { tsp_rt_encoding_utf8_decode(input.as_ptr(), input.len(), &mut output) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(decode(output), b"ok");

    let invalid = [0xC0, 0xAF];
    // SAFETY: `invalid` is readable and `output` is writable.
    let status =
        unsafe { tsp_rt_encoding_utf8_decode(invalid.as_ptr(), invalid.len(), &mut output) };
    assert_eq!(status, TspRtStatus::InvalidUtf8);
    assert!(output.data.is_null());
}

#[test]
fn unicode_and_float_ffi_return_owned_results() {
    let mut output = TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    let sharp_s = "ß".as_bytes();
    // SAFETY: input/output are valid for the call.
    let status = unsafe { tsp_rt_unicode_to_upper(sharp_s.as_ptr(), sharp_s.len(), &mut output) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(decode(output), "SS".as_bytes());

    // SAFETY: output is writable.
    let status = unsafe { tsp_rt_float_to_exponential(1234.5, 2, &mut output) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(decode(output), b"1.23e+3");

    // SAFETY: output is writable; the argument is deliberately out of range.
    let status = unsafe { tsp_rt_float_to_radix(10.0, 37, &mut output) };
    assert_eq!(status, TspRtStatus::OutOfRange);
    assert_eq!(tsp_rt_float_min_value().to_bits(), 5e-324f64.to_bits());
}

#[test]
fn math_ffi_handles_nan_and_checked_bounds() {
    assert!(tsp_rt_math_pow(f64::NAN, 2.0).is_nan());
    let mut result = 0.0;
    // SAFETY: result is writable.
    let status = unsafe { tsp_rt_math_clamp_f64(1.0, 3.0, 2.0, &mut result) };
    assert_eq!(status, TspRtStatus::OutOfRange);
    // SAFETY: result is writable.
    let status = unsafe { tsp_rt_math_clamp_f64(4.0, 2.0, 3.0, &mut result) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(result, 3.0);

    let values = [1.0e100, 1.0, -1.0e100];
    // SAFETY: values and result are valid for the call.
    let status = unsafe { tsp_rt_math_sum_precise(values.as_ptr(), values.len(), &mut result) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(result, 1.0);
}
