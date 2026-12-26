//! C ABI for Date calendar arithmetic. Host-local time zones are supplied by
//! callbacks backed by the host C library's `mktime` and `localtime`; all
//! civil math and ISO parsing/formatting lives in `core::date`.

use std::ptr;
use std::slice;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::date::{self, Components, Zone};

/// Host callback used when resolving a civil date in the local time zone.
pub type TspRtLocalToUtcFn =
    Option<unsafe extern "C" fn(i64, i32, i32, i32, i32, i32, *mut i64) -> bool>;

/// Host callback used when decomposing an instant in the local time zone.
pub type TspRtLocalComponentsFn = Option<unsafe extern "C" fn(f64, *mut i64) -> bool>;

fn local_seconds(
    callback: TspRtLocalToUtcFn,
    year: i64,
    month_index: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
) -> Option<f64> {
    let callback = callback?;
    let mut seconds = 0i64;
    let valid = unsafe { callback(year, month_index, day, hour, minute, second, &mut seconds) };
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
    month_index: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millisecond: i64,
    has_offset: bool,
    offset_minutes: i64,
    local_to_utc: TspRtLocalToUtcFn,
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
    let (Some(month_index), Some(day), Some(hour), Some(minute), Some(second), Some(millisecond)) = (
        i32::try_from(month_index).ok(),
        i32::try_from(day).ok(),
        i32::try_from(hour).ok(),
        i32::try_from(minute).ok(),
        i32::try_from(second).ok(),
        i32::try_from(millisecond).ok(),
    ) else {
        return TspRtStatus::OutOfRange;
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
    match date::from_parts(
        &components,
        zone,
        |year, month, day, hour, minute, second| {
            local_seconds(local_to_utc, year, month, day, hour, minute, second)
        },
    ) {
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
    local_to_utc: TspRtLocalToUtcFn,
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
    match date::resolve(parsed, |year, month, day, hour, minute, second| {
        local_seconds(local_to_utc, year, month, day, hour, minute, second)
    }) {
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

/// Returns the current wall-clock time in Unix milliseconds.
#[no_mangle]
pub extern "C" fn tsp_rt_date_now_ms() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            duration.as_secs() as f64 * 1000.0 + f64::from(duration.subsec_nanos()) / 1_000_000.0
        }
        Err(error) => {
            let duration = error.duration();
            -(duration.as_secs() as f64 * 1000.0 + f64::from(duration.subsec_nanos()) / 1_000_000.0)
        }
    }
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
    local_components: TspRtLocalComponentsFn,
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
        let Some(local_components) = local_components else {
            return TspRtStatus::InvalidArgument;
        };
        let mut values = [0i64; 8];
        if !unsafe { local_components(milliseconds, values.as_mut_ptr()) } {
            return TspRtStatus::InvalidArgument;
        }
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
