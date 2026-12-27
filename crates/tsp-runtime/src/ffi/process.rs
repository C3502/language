use crate::abi::{TspRtBytes, TspRtStatus};
use crate::core::process;
use crate::ffi::{empty_bytes, input, into_bytes, OK};

unsafe fn write_string(value: Option<String>, out: *mut TspRtBytes) -> TspRtStatus {
    if out.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    let output = unsafe { &mut *out };
    *output = empty_bytes();
    if let Some(value) = value {
        *output = into_bytes(value.into_bytes());
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_process_env(
    name: *const u8,
    len: usize,
    out: *mut TspRtBytes,
) -> TspRtStatus {
    let mut present = false;
    unsafe { tsp_rt_process_env_with_presence(name, len, out, &mut present) }
}

/// As with `tsp_rt_process_env`, the caller owns `out`. The presence flag
/// distinguishes a missing variable from an empty one without allocating.
#[no_mangle]
pub unsafe extern "C" fn tsp_rt_process_env_with_presence(
    name: *const u8,
    len: usize,
    out: *mut TspRtBytes,
    present: *mut bool,
) -> TspRtStatus {
    if out.is_null() || present.is_null() {
        return TspRtStatus::InvalidArgument;
    }
    unsafe { *present = false };
    let Ok(bytes) = (unsafe { input(name, len) }) else {
        return TspRtStatus::InvalidArgument;
    };
    let Ok(name) = std::str::from_utf8(bytes) else {
        return TspRtStatus::InvalidUtf8;
    };
    let value = process::environment(name);
    unsafe { *present = value.is_some() };
    unsafe { write_string(value, out) }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_rt_process_current_dir(out: *mut TspRtBytes) -> TspRtStatus {
    let value = process::current_dir()
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    unsafe { write_string(value, out) }
}

#[no_mangle]
pub extern "C" fn tsp_rt_process_flush_stdout() -> TspRtStatus {
    if process::flush_stdout().is_ok() {
        OK
    } else {
        TspRtStatus::IoError
    }
}

#[no_mangle]
pub extern "C" fn tsp_rt_process_flush_stderr() -> TspRtStatus {
    if process::flush_stderr().is_ok() {
        OK
    } else {
        TspRtStatus::IoError
    }
}

/// Terminates the current process after its caller flushes standard streams.
#[no_mangle]
pub extern "C" fn tsp_rt_process_exit(code: i32) -> ! {
    process::exit(code)
}
