use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_timers_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    async_rt::timers_builtin(&cstr(nm), vals(a, n))
}

#[no_mangle]
pub extern "C" fn tsp_step_timer_jobs() -> bool {
    async_rt::try_step_timer_jobs()
}
