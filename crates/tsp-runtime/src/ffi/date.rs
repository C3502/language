//! C ABI for Date calendar arithmetic. Host-local time zones are supplied by
//! two tiny C hooks backed by `mktime` and `localtime`; all civil math and ISO
//! parsing/formatting lives in `core::date`.

use std::ptr;
use std::slice;

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::date::{self, Components, Zone};

unsafe extern "C" {
    fn tsp_date_host_local_to_utc(
        year: i64,
        month_index: i32,
        day: i32,
        hour: i32,
        minute: i32,
        second: i32,
        out_seconds: *mut i64,
    ) -> bool;
    fn tsp_date_host_local_components(milliseconds: f64, out: *mut i64);
}

fn local_seconds(
    year: i64,
    month_index: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> Option<f64> {
    let mut seconds = 0i64;
    let valid = unsafe {
        tsp_date_host_local_to_utc(year, month_index, day, hour, minute, second, &mut seconds)
    };
    valid.then_some(seconds as f64)
}

fn input<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        Some(&[])
    } else if data.is_null() || len > isize::MAX as usize {
        None
    } else {
        Some(unsafe { slice::from_raw_parts(data, len) })
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_date_from_parts(
    year: i64,
    month_index: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
    millisecond: i32,
    has_offset: bool,
    offset_minutes: i64,
    out: *mut f64,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let zone = if has_offset {
        Zone::Offset(offset_minutes)
    } else {
        Zone::Local
    };
    let components = date::Components {
        year,
        month_index,
        day,
        weekday: 0,
        hour,
        minute,
        second,
        millisecond,
    };
    match date::from_parts(&components, zone, local_seconds) {
        Some(value) => {
            unsafe { *out = value };
            TspRtStatus::Ok
        }
        None => TspRtStatus::OutOfRange,
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_date_parse_iso(
    text: *const u8,
    len: usize,
    out: *mut f64,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let Some(text) = input(text, len) else {
        return TspRtStatus::InvalidArgument;
    };
    let Some(parsed) = date::parse_iso(text) else {
        return TspRtStatus::InvalidArgument;
    };
    match date::resolve(parsed, local_seconds) {
        Some(value) => {
            unsafe { *out = value };
            TspRtStatus::Ok
        }
        None => TspRtStatus::OutOfRange,
    }
}

fn owned(bytes: Vec<u8>) -> TspRtBytes {
    if bytes.is_empty() {
        return TspRtBytes {
            data: ptr::null_mut(),
            len: 0,
        };
    }
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    TspRtBytes {
        data: Box::into_raw(boxed).cast::<u8>(),
        len,
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_date_format_iso(
    milliseconds: f64,
    out: *mut TspRtBytes,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    unsafe { *out = owned(date::format_iso(milliseconds).into_bytes()) };
    TspRtStatus::Ok
}

fn write_components(components: Components, out: *mut i64) {
    let values = [
        components.year,
        i64::from(components.month_index),
        i64::from(components.day),
        i64::from(components.weekday),
        i64::from(components.hour),
        i64::from(components.minute),
        i64::from(components.second),
        i64::from(components.millisecond),
    ];
    for (index, value) in values.into_iter().enumerate() {
        unsafe { *out.add(index) = value };
    }
}

/// Writes `[year, monthIndex, day, weekday, hour, minute, second, millisecond]`.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_date_components(
    milliseconds: f64,
    utc: bool,
    out: *mut i64,
) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    if !milliseconds.is_finite() || milliseconds.abs() > date::MAX_MILLISECONDS {
        return TspRtStatus::OutOfRange;
    }
    if utc {
        write_components(date::utc_components(milliseconds), out);
    } else {
        let mut values = [0i64; 8];
        unsafe { tsp_date_host_local_components(milliseconds, values.as_mut_ptr()) };
        for (index, value) in values.into_iter().enumerate() {
            unsafe { *out.add(index) = value };
        }
    }
    TspRtStatus::Ok
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_date_timestamp(milliseconds: f64, out: *mut i64) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    match date::checked_timestamp(milliseconds) {
        Some(value) => {
            unsafe { *out = value };
            TspRtStatus::Ok
        }
        None => TspRtStatus::OutOfRange,
    }
}
