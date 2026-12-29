use std::ptr;

use super::json::{tsp_rt_json_parse, tsp_rt_json_stringify, TspRtJsonOutcome};
use super::parse::{tsp_rt_float_parse, tsp_rt_int_parse, tsp_rt_int_to_radix};
use super::process::tsp_rt_process_env;
use super::string::{
    tsp_rt_str_compare, tsp_rt_str_normalize, tsp_rt_str_pad, tsp_rt_str_repeat,
    tsp_rt_str_replace, tsp_rt_str_split,
};
use super::timer::{tsp_rt_timer_now_ms, tsp_rt_timer_sleep_ms};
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

fn empty_json_outcome() -> TspRtJsonOutcome {
    TspRtJsonOutcome {
        bytes: empty_bytes(),
        error: ptr::null(),
        error_len: 0,
        error_position: 0,
    }
}

fn empty_bytes() -> TspRtBytes {
    TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    }
}

fn unpack_split(bytes: Vec<u8>) -> Vec<Vec<u8>> {
    let mut parts = Vec::new();
    let mut position = 0;
    while position < bytes.len() {
        let length = u32::from_le_bytes(
            bytes[position..position + 4]
                .try_into()
                .expect("split output has a length prefix"),
        ) as usize;
        position += 4;
        parts.push(bytes[position..position + length].to_vec());
        position += length;
    }
    assert_eq!(position, bytes.len());
    parts
}

#[test]
fn json_ffi_covers_owned_tokens_errors_and_pointer_validation() {
    let mut output = empty_json_outcome();
    assert_eq!(
        unsafe { tsp_rt_json_parse(ptr::null(), 1, &mut output) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_json_parse(b"true".as_ptr(), 4, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );

    let source = br#"{"a":[true,null,-1.5],"s":"x"}"#;
    assert_eq!(
        unsafe { tsp_rt_json_parse(source.as_ptr(), source.len(), &mut output) },
        TspRtStatus::Ok
    );
    assert!(output.error.is_null());
    let tokens = decode(output.bytes);
    assert!(!tokens.is_empty());

    let mut formatted = empty_json_outcome();
    assert_eq!(
        unsafe { tsp_rt_json_stringify(tokens.as_ptr(), tokens.len(), 2, &mut formatted) },
        TspRtStatus::Ok
    );
    assert_eq!(
        decode(formatted.bytes),
        b"{\n  \"a\": [\n    true,\n    null,\n    -1.5\n  ],\n  \"s\": \"x\"\n}"
    );

    let invalid_json = b"{";
    assert_eq!(
        unsafe { tsp_rt_json_parse(invalid_json.as_ptr(), invalid_json.len(), &mut output) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { slice::from_raw_parts(output.error, output.error_len) },
        b"expected string property name"
    );
    assert!(output.bytes.data.is_null());

    assert_eq!(
        unsafe { tsp_rt_json_stringify(ptr::null(), 1, 0, &mut formatted) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_json_stringify(ptr::null(), 0, 0, &mut formatted) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { slice::from_raw_parts(formatted.error, formatted.error_len) },
        b"unexpected end of token stream"
    );
}

#[test]
fn string_ffi_covers_utf16_operations_and_error_mapping() {
    assert_eq!(
        unsafe { tsp_rt_str_compare(b"a".as_ptr(), 1, b"b".as_ptr(), 1) },
        -1
    );
    assert_eq!(
        unsafe { tsp_rt_str_compare(b"a".as_ptr(), 1, b"a".as_ptr(), 1) },
        0
    );
    assert_eq!(
        unsafe { tsp_rt_str_compare(b"b".as_ptr(), 1, b"a".as_ptr(), 1) },
        1
    );
    assert_eq!(
        unsafe { tsp_rt_str_compare(ptr::null(), 1, b"a".as_ptr(), 1) },
        0
    );

    let mut output = empty_bytes();
    assert_eq!(
        unsafe { tsp_rt_str_repeat(b"ab".as_ptr(), 2, 3, &mut output) },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), b"ababab");
    assert_eq!(
        unsafe { tsp_rt_str_repeat(b"ab".as_ptr(), 2, -1, &mut output) },
        TspRtStatus::OutOfRange
    );
    output = empty_bytes();
    assert!(output.data.is_null());

    let fill = "😀".as_bytes();
    assert_eq!(
        unsafe {
            tsp_rt_str_pad(
                b"a".as_ptr(),
                1,
                fill.as_ptr(),
                fill.len(),
                3,
                true,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), b"\xF0\x9F\x98\x80a");
    assert_eq!(
        unsafe {
            tsp_rt_str_pad(
                b"a".as_ptr(),
                1,
                fill.as_ptr(),
                fill.len(),
                3,
                false,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), b"a\xF0\x9F\x98\x80");
    output = empty_bytes();
    assert_eq!(
        unsafe { tsp_rt_str_pad(b"a".as_ptr(), 1, ptr::null(), 1, 3, false, &mut output,) },
        TspRtStatus::InvalidArgument
    );

    assert_eq!(
        unsafe {
            tsp_rt_str_replace(
                b"aba".as_ptr(),
                3,
                b"a".as_ptr(),
                1,
                b"[$&]".as_ptr(),
                4,
                false,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), b"[a]ba");
    assert_eq!(
        unsafe {
            tsp_rt_str_replace(
                b"aba".as_ptr(),
                3,
                b"a".as_ptr(),
                1,
                b"$$".as_ptr(),
                2,
                true,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), b"$b$");
    output = empty_bytes();
    assert_eq!(
        unsafe {
            tsp_rt_str_replace(
                b"aba".as_ptr(),
                3,
                ptr::null(),
                1,
                b"x".as_ptr(),
                1,
                true,
                &mut output,
            )
        },
        TspRtStatus::InvalidArgument
    );

    assert_eq!(
        unsafe {
            tsp_rt_str_normalize(
                "e\u{301}".as_bytes().as_ptr(),
                "e\u{301}".len(),
                crate::core::string::NORMALIZE_NFC,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(decode(output), "é".as_bytes());
    output = empty_bytes();
    assert_eq!(
        unsafe { tsp_rt_str_normalize("é".as_bytes().as_ptr(), "é".len(), 99, &mut output,) },
        TspRtStatus::InvalidArgument
    );
    assert!(output.data.is_null());

    let value = b"a,b,c";
    assert_eq!(
        unsafe {
            tsp_rt_str_split(
                value.as_ptr(),
                value.len(),
                b",".as_ptr(),
                1,
                true,
                2,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(
        unpack_split(decode(output)),
        vec![b"a".to_vec(), b"b".to_vec()]
    );
    assert_eq!(
        unsafe {
            tsp_rt_str_split(
                value.as_ptr(),
                value.len(),
                ptr::null(),
                0,
                false,
                -1,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(unpack_split(decode(output)), vec![value.to_vec()]);
    assert_eq!(
        unsafe {
            tsp_rt_str_split(
                value.as_ptr(),
                value.len(),
                b"".as_ptr(),
                0,
                true,
                -1,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert_eq!(
        unpack_split(decode(output)),
        vec![
            b"a".to_vec(),
            b",".to_vec(),
            b"b".to_vec(),
            b",".to_vec(),
            b"c".to_vec()
        ]
    );
    assert_eq!(
        unsafe {
            tsp_rt_str_split(
                value.as_ptr(),
                value.len(),
                b",".as_ptr(),
                1,
                true,
                0,
                &mut output,
            )
        },
        TspRtStatus::Ok
    );
    assert!(decode(output).is_empty());
}

#[test]
fn numeric_parse_ffi_maps_core_errors_and_returns_owned_radix_text() {
    let mut integer = 0i64;
    assert_eq!(
        unsafe { tsp_rt_int_parse(b"10".as_ptr(), 2, 10, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_int_parse(ptr::null(), 1, 10, &mut integer) },
        TspRtStatus::InvalidArgument
    );
    let text = "\u{a0}-ff\u{a0}".as_bytes();
    assert_eq!(
        unsafe { tsp_rt_int_parse(text.as_ptr(), text.len(), 16, &mut integer) },
        TspRtStatus::Ok
    );
    assert_eq!(integer, -255);
    assert_eq!(
        unsafe { tsp_rt_int_parse(b"10".as_ptr(), 2, 1, &mut integer) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_int_parse(b"".as_ptr(), 0, 10, &mut integer) },
        TspRtStatus::OutOfRange
    );
    assert_eq!(
        unsafe { tsp_rt_int_parse(b"9223372036854775808".as_ptr(), 19, 10, &mut integer) },
        TspRtStatus::OutOfRange
    );

    let mut float = 0.0f64;
    assert_eq!(
        unsafe { tsp_rt_float_parse(b"1.5".as_ptr(), 3, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_float_parse(ptr::null(), 1, &mut float) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_float_parse(b" -1.25e2 ".as_ptr(), 9, &mut float) },
        TspRtStatus::Ok
    );
    assert_eq!(float, -125.0);
    assert_eq!(
        unsafe { tsp_rt_float_parse(b"nan".as_ptr(), 3, &mut float) },
        TspRtStatus::OutOfRange
    );

    let mut bytes = TspRtBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { tsp_rt_int_to_radix(i64::MIN, 16, ptr::null_mut()) },
        TspRtStatus::InvalidArgument
    );
    assert_eq!(
        unsafe { tsp_rt_int_to_radix(1, 1, &mut bytes) },
        TspRtStatus::OutOfRange
    );
    assert!(bytes.data.is_null());
    assert_eq!(
        unsafe { tsp_rt_int_to_radix(i64::MIN, 16, &mut bytes) },
        TspRtStatus::Ok
    );
    assert_eq!(decode(bytes), b"-8000000000000000");
}

#[test]
fn timer_ffi_exposes_monotonic_clock_and_successful_sleep() {
    let before = tsp_rt_timer_now_ms();
    assert_eq!(tsp_rt_timer_sleep_ms(0), TspRtStatus::Ok);
    let after = tsp_rt_timer_now_ms();
    assert!(after >= before);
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
