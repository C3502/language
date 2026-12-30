use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_math_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    stdlib::math_call(&cstr(nm), vals(a, n))
}
