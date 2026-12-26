use crate::abi::TspRtStatus;
use crate::core::timer;

/// Returns a monotonic millisecond timestamp suitable for timer deadlines.
#[no_mangle]
pub extern "C" fn tsp_rt_timer_now_ms() -> u64 {
    timer::now_ms()
}

/// Sleeps until the requested monotonic delay has elapsed.
#[no_mangle]
pub extern "C" fn tsp_rt_timer_sleep_ms(milliseconds: u64) -> TspRtStatus {
    timer::sleep_ms(milliseconds);
    TspRtStatus::Ok
}
