use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_promise_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    async_rt::promise_builtin(&cstr(nm), vals(a, n))
}
