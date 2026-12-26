//! Regression coverage for parser and runtime hardening limits.
//!
//! The public surface has two relevant entry points: the pure-Rust regular
//! expression engine and the C ABI consumed by the backend runtime.

use std::time::{Duration, Instant};

use tsp_runtime::abi::{TspRtBytes, TspRtStatus};
use tsp_runtime::core::regexp::{Regex, RegexError};

extern "C" {
    fn tsp_rt_regexp_exec(
        pattern: *const u8,
        pattern_len: usize,
        flags: *const u8,
        flags_len: usize,
        text: *const u8,
        text_len: usize,
        start: usize,
        sticky: bool,
        out: *mut TspRtBytes,
    ) -> TspRtStatus;
    fn tsp_rt_date_from_parts(
        year: i64,
        month_index: i64,
        day: i64,
        hour: i64,
        minute: i64,
        second: i64,
        millisecond: i64,
        has_offset: bool,
        offset_minutes: i64,
        local_to_utc: *const std::ffi::c_void,
        out: *mut f64,
    ) -> TspRtStatus;
    fn tsp_rt_free_bytes(data: *mut u8, len: usize);
}

#[test]
fn regexp_catastrophic_backtracking_exhausts_budget_without_hanging() {
    let pattern = Regex::compile("(a+)+b", "u").expect("compile pathological pattern");
    let text = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaac";
    let started = Instant::now();

    assert!(pattern.exec(text, 0).is_none());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "pathological RegExp took {:?}; the engine must enforce a step budget",
        started.elapsed()
    );
}

#[test]
fn regexp_excessive_group_nesting_reports_a_parse_error() {
    let pattern = format!("{}a{}", "(".repeat(200), ")".repeat(200));

    assert!(matches!(
        Regex::compile(&pattern, "u"),
        Err(RegexError::Pattern(_))
    ));
}

unsafe fn exec(word: &[u8], start: usize, sticky: bool) -> (TspRtStatus, Vec<i64>) {
    let pattern = b"a";
    let flags = b"";
    let mut output = tsp_runtime::abi::TspRtBytes {
        data: std::ptr::null_mut(),
        len: 0,
    };

    let status = unsafe {
        tsp_rt_regexp_exec(
            pattern.as_ptr(),
            pattern.len(),
            flags.as_ptr(),
            flags.len(),
            word.as_ptr(),
            word.len(),
            start,
            sticky,
            &mut output,
        )
    };
    let result = if output.data.is_null() {
        Vec::new()
    } else {
        let result = unsafe { std::slice::from_raw_parts(output.data, output.len) }
            .as_chunks::<8>()
            .0
            .iter()
            .map(|bytes| i64::from_le_bytes(*bytes))
            .collect::<Vec<_>>();
        unsafe { tsp_rt_free_bytes(output.data, output.len) };
        result
    };
    (status, result)
}

#[test]
fn regexp_ffi_positions_are_utf16_code_units() {
    // The UTF-16 units are [0xD83D, 0xDE00, 0x0061]; `a` starts at unit 2.
    let (status, result) = unsafe { exec("😀a".as_bytes(), 0, false) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(&result[..4], &[1, 2, 3, 1]);

    let (status, result) = unsafe { exec("😀a".as_bytes(), 2, true) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(&result[..4], &[1, 2, 3, 1]);

    let (status, result) = unsafe { exec("😀a".as_bytes(), 0, true) };
    assert_eq!(status, TspRtStatus::Ok);
    assert_eq!(&result[..4], &[0, 0, 0, 0]);
}

#[test]
fn date_ffi_rejects_large_day_before_integer_truncation() {
    let mut result = 0.0_f64;

    let status = unsafe {
        tsp_rt_date_from_parts(
            2024,
            0,
            (1_i64 << 32) + 1,
            0,
            0,
            0,
            0,
            true,
            0,
            std::ptr::null(),
            &mut result,
        )
    };

    assert_eq!(status, TspRtStatus::OutOfRange);
}
