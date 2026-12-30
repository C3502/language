use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_date_builtin(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        stdlib::date_builtin(&cstr(nm), vals(a, n))
    })
}
