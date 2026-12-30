use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_promise_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::promise_builtin(&cstr(nm), vals(a, n))
    })
}
