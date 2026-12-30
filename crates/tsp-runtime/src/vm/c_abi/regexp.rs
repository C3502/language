use super::*;

#[no_mangle]
pub unsafe extern "C" fn tsp_call_regexp_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        crate::vm::regexp::call_regexp_builtin(&cstr(nm), vals(a, n))
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_regexp_literal(
    p: *const c_char,
    n: usize,
    f: *const c_char,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let pattern = if p.is_null() {
            String::new()
        } else {
            String::from_utf8_lossy(slice::from_raw_parts(p.cast(), n)).into_owned()
        };
        crate::vm::regexp::call_regexp_builtin(
            "RegExp.literal",
            &[
                primitive::str_from_str(&pattern),
                primitive::str_from_str(&cstr(f)),
            ],
        )
    })
}
