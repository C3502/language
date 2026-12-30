use super::*;

#[no_mangle]
pub extern "C" fn tsp_process_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let name = cstr(nm);
        if name == "Process.getCurrentProcess" {
            return object::builtin_new_c("Process", tsp_process_call);
        }
        stdlib::process_call(&name, vals(a, n))
    })
}
