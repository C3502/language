use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_call_json_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    crate::vm::json::call_json_builtin(&cstr(nm), vals(a, n))
}
