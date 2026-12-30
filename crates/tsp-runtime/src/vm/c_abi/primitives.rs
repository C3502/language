use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_primitive_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::primitive_builtin(&cstr(nm), vals(a, n))
}
