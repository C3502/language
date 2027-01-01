//! C ABI for the handle-GC VM.
//!
//! This is intentionally a very small translation layer: generated C only
//! sees opaque 16-byte values, while all object ownership and dispatch remain
//! in the safe Rust VM.
#![allow(clippy::missing_safety_doc)]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

use super::abi::{
    self, VmAsyncFrame, VmAsyncGenFrame, VmAsyncGenStep, VmAsyncStep, VmClassMeta, VmEnumMeta,
    VmFn, VmGeneratorStep, VmObjKind, VmResult, VmRootFrame, VmValue,
};
use super::async_rt::{self, AsyncGenStep, AsyncStep, GeneratorStep};
use super::collections;
use super::error;
use super::heap::HeapObject;
use super::object;
use super::primitive;
use super::stdlib;
use super::{with_heap, with_runtime};

type CCallback = extern "C" fn(*const c_char, u32, *const VmValue) -> VmValue;

pub mod date;
pub mod encoding;
pub mod json;
pub mod math;
pub mod primitives;
pub mod process;
pub mod promise;
pub mod regexp;
pub mod timers;

fn c_trap(message: &str) -> ! {
    eprintln!("Trap: {message}");
    std::process::exit(1)
}

/// Keep Rust panics inside the C ABI boundary and report traps through the
/// runtime's existing pending-error protocol.
pub(crate) fn c_abi_guard<T>(default: T, function: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(function)) {
        Ok(value) => value,
        Err(payload) => {
            let message = payload
                .downcast_ref::<error::TrapPayload>()
                .map(|payload| payload.0.as_str())
                .unwrap_or("panic in tsp-runtime C ABI");
            let runtime_error = error::std_error_new("RuntimeError", message);
            error::raise(runtime_error);
            default
        }
    }
}

fn cstr(value: *const c_char) -> String {
    if value.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned()
    }
}
fn vals(args: *const VmValue, count: u32) -> &'static [VmValue] {
    if args.is_null() || count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(args, count as usize) }
    }
}

const TRANSIENT_CSTR_CAPACITY: usize = 256;

thread_local! {
    static TRANSIENT_CSTRS: RefCell<VecDeque<CString>> = const { RefCell::new(VecDeque::new()) };
}

fn transient_cstr(text: Vec<u8>) -> *const c_char {
    let value = CString::new(text).unwrap_or_else(|error| {
        CString::new(
            error
                .into_vec()
                .into_iter()
                .take_while(|byte| *byte != 0)
                .collect::<Vec<_>>(),
        )
        .expect("NUL bytes were removed")
    });
    TRANSIENT_CSTRS.with(|pool| {
        let mut pool = pool.borrow_mut();
        let capacity = pool.capacity();
        if capacity < TRANSIENT_CSTR_CAPACITY {
            pool.reserve(TRANSIENT_CSTR_CAPACITY - capacity);
        }
        if pool.len() == TRANSIENT_CSTR_CAPACITY {
            pool.pop_front();
        }
        pool.push_back(value);
        pool.back()
            .expect("transient C string was just pushed")
            .as_ptr()
    })
}

fn clear_transient_cstrs() {
    TRANSIENT_CSTRS.with(|pool| pool.borrow_mut().clear());
}

#[no_mangle]
pub extern "C" fn tsp_iadd(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::iadd(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_isub(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::isub(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_imul(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::imul(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_idiv(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::idiv(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_irem(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::irem(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_ipow(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::ipow(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_ineg(a: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::ineg(a))
}
#[no_mangle]
pub extern "C" fn tsp_bitand(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::bitand(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_bitor(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::bitor(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_bitxor(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::bitxor(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_bitnot(a: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::bitnot(a))
}
#[no_mangle]
pub extern "C" fn tsp_shl(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::shl(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_shr(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::shr(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_ushr(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::ushr(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fadd(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fadd(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fsub(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fsub(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fmul(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fmul(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fdiv(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fdiv(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_frem(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::frem(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fpow(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fpow(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_fneg(a: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::fneg(a))
}
#[no_mangle]
pub extern "C" fn tsp_truthy(a: VmValue) -> bool {
    primitive::truthy(a)
}
#[no_mangle]
pub extern "C" fn tsp_eq(a: VmValue, b: VmValue) -> bool {
    primitive::eq(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_lt(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::lt(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_le(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::le(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_gt(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::gt(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_ge(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::ge(a, b))
}

#[no_mangle]
pub unsafe extern "C" fn tsp_instanceof(v: VmValue, d: *const super::abi::VmTypeDesc) -> bool {
    if d.is_null() {
        return false;
    }
    c_abi_guard(false, || unsafe { object::instanceof(v, &*d) })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_checked_cast(v: VmValue, d: *const super::abi::VmTypeDesc) -> VmValue {
    if d.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::checked_cast(v, &*d)
    })
}
#[no_mangle]
pub extern "C" fn tsp_to_string(a: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::to_string(a))
}
#[no_mangle]
pub extern "C" fn tsp_str_from_literal(p: *const c_char, n: usize) -> VmValue {
    let bytes = if p.is_null() {
        &[]
    } else {
        unsafe { slice::from_raw_parts(p.cast::<u8>(), n) }
    };
    c_abi_guard(VmValue::undefined(), || primitive::str_from_bytes(bytes))
}
#[no_mangle]
pub extern "C" fn tsp_str_from_cstr(p: *const c_char) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::str_from_str(&cstr(p)))
}
#[no_mangle]
pub extern "C" fn tsp_str_concat(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::str_concat(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_str_eq(a: VmValue, b: VmValue) -> bool {
    primitive::str_eq(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_str_cmp(a: VmValue, b: VmValue) -> i32 {
    c_abi_guard(0, || primitive::str_cmp(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_str_index(a: VmValue, b: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::str_index(a, b))
}
#[no_mangle]
pub extern "C" fn tsp_str_slice_units(a: VmValue, s: i64, e: i64) -> VmValue {
    c_abi_guard(VmValue::undefined(), || primitive::str_slice_units(a, s, e))
}
#[no_mangle]
pub extern "C" fn tsp_str_code_point_count(a: VmValue) -> usize {
    c_abi_guard(0, || primitive::str_code_point_count(a))
}
#[no_mangle]
pub extern "C" fn tsp_str_char_code_at(a: VmValue, i: i64) -> bool {
    c_abi_guard(false, || primitive::str_char_code_at(a, i).is_some())
}
#[no_mangle]
pub extern "C" fn tsp_value_to_cstr(a: VmValue) -> *const c_char {
    c_abi_guard(std::ptr::null(), || {
        transient_cstr(primitive::value_to_string(a))
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_register_class_meta(meta: *const VmClassMeta) -> u32 {
    if meta.is_null() {
        return 0;
    }
    c_abi_guard(0, || unsafe { object::register_class_meta(&*meta) })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_obj_new(meta: *const VmClassMeta) -> VmValue {
    if meta.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe { object::obj_new(&*meta) })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_class_new(meta: *const VmClassMeta) -> VmValue {
    if meta.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::class_new(&*meta)
    })
}
#[no_mangle]
pub extern "C" fn tsp_obj_type_id(value: VmValue) -> u32 {
    value
        .as_obj()
        .and_then(|id| with_heap(|h| h.object(id).map(HeapObject::type_id)))
        .unwrap_or(0)
}
#[no_mangle]
pub extern "C" fn tsp_is_obj_kind(value: VmValue, kind: u32) -> bool {
    VmObjKind::try_from(kind).is_ok_and(|kind| primitive::is_obj_kind(value, kind))
}
#[no_mangle]
pub extern "C" fn tsp_box_new(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::box_new(v))
}
#[no_mangle]
pub extern "C" fn tsp_box_get(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::box_get(v))
}
#[no_mangle]
pub extern "C" fn tsp_box_set(v: VmValue, n: VmValue) {
    c_abi_guard((), || object::box_set(v, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_closure_new(f: VmFn, n: u32, caps: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        object::closure_new(f, vals(caps, n))
    })
}
#[no_mangle]
pub extern "C" fn tsp_closure_capture(v: VmValue, i: u32) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::closure_capture(v, i))
}
#[no_mangle]
pub extern "C" fn tsp_call_value(v: VmValue, n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::call_value(v, vals(a, n)))
}

/// Pushes one keyed capability bag for the duration of a capability-aware
/// call. The bag lives beside ordinary arguments and never shifts their
/// positions.
unsafe fn capability_bag(
    keys: *const *const c_char,
    values: *const VmValue,
    count: u32,
) -> HashMap<String, VmValue> {
    let mut bag = HashMap::with_capacity(count as usize);
    if count == 0 || keys.is_null() || values.is_null() {
        return bag;
    }
    let keys = slice::from_raw_parts(keys, count as usize);
    let values = slice::from_raw_parts(values, count as usize);
    for (key, value) in keys.iter().zip(values) {
        bag.insert(cstr(*key), *value);
    }
    bag
}

struct CapabilityScope;

impl Drop for CapabilityScope {
    fn drop(&mut self) {
        with_runtime(|runtime| {
            runtime.capability_scopes.pop();
        });
    }
}

fn push_capability_scope(
    keys: *const *const c_char,
    values: *const VmValue,
    count: u32,
) -> Option<CapabilityScope> {
    if count == 0 {
        return None;
    }
    let bag = unsafe { capability_bag(keys, values, count) };
    with_runtime(|runtime| runtime.capability_scopes.push(bag));
    Some(CapabilityScope)
}

#[no_mangle]
pub unsafe extern "C" fn tsp_cap_push(
    count: u32,
    keys: *const *const c_char,
    values: *const VmValue,
) {
    let bag = capability_bag(keys, values, count);
    with_runtime(|runtime| runtime.capability_scopes.push(bag));
}

#[no_mangle]
pub extern "C" fn tsp_cap_pop() {
    with_runtime(|runtime| {
        runtime.capability_scopes.pop();
    });
}

#[no_mangle]
pub unsafe extern "C" fn tsp_cap_get(key: *const c_char) -> VmValue {
    let name = cstr(key);
    c_abi_guard(VmValue::undefined(), || {
        with_runtime(|runtime| {
            for scope in runtime.capability_scopes.iter().rev() {
                if let Some(value) = scope.get(&name) {
                    return *value;
                }
            }
            error::trap(&format!("missing injected capability: {name}"));
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_call_value_caps(
    v: VmValue,
    n: u32,
    a: *const VmValue,
    ncaps: u32,
    cap_keys: *const *const c_char,
    cap_values: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let _caps = push_capability_scope(cap_keys, cap_values, ncaps);
        object::call_value(v, vals(a, n))
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_call_fn_caps(
    f: VmFn,
    self_val: VmValue,
    closure: VmValue,
    argc: u32,
    args: *const VmValue,
    ncaps: u32,
    cap_keys: *const *const c_char,
    cap_values: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let _caps = push_capability_scope(cap_keys, cap_values, ncaps);
        f(self_val, closure, argc, args)
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_call_method_caps(
    v: VmValue,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
    ncaps: u32,
    cap_keys: *const *const c_char,
    cap_values: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let _caps = push_capability_scope(cap_keys, cap_values, ncaps);
        object::call_method(v, &cstr(name), vals(a, n))
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_call_super_method_caps(
    v: VmValue,
    meta: *const VmClassMeta,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
    ncaps: u32,
    cap_keys: *const *const c_char,
    cap_values: *const VmValue,
) -> VmValue {
    if meta.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        let _caps = push_capability_scope(cap_keys, cap_values, ncaps);
        object::call_super_method(v, &*meta, &cstr(name), vals(a, n))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_method(
    v: VmValue,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        object::call_method(v, &cstr(name), vals(a, n))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_super_method(
    v: VmValue,
    meta: *const VmClassMeta,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    if meta.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::call_super_method(v, &*meta, &cstr(name), vals(a, n))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_get(v: VmValue, n: *const c_char) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::member_get(v, &cstr(n)))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_set(v: VmValue, n: *const c_char, x: VmValue) {
    c_abi_guard((), || object::member_set(v, &cstr(n), x))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_get_super(
    v: VmValue,
    m: *const VmClassMeta,
    n: *const c_char,
) -> VmValue {
    if m.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::member_get_super(v, &*m, &cstr(n))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_set_super(
    v: VmValue,
    m: *const VmClassMeta,
    n: *const c_char,
    x: VmValue,
) {
    if m.is_null() {
        return;
    }
    c_abi_guard((), || unsafe {
        object::member_set_super(v, &*m, &cstr(n), x)
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_get_method_group(
    v: VmValue,
    m: *const VmClassMeta,
    slots: *const *const c_char,
    count: u32,
) -> VmValue {
    let names = if slots.is_null() {
        &[]
    } else {
        slice::from_raw_parts(slots, count as usize)
    };
    let owned: Vec<String> = names.iter().map(|p| cstr(*p)).collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::method_group(v, if m.is_null() { None } else { Some(&*m) }, &refs)
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_get_static_method_group(
    v: VmValue,
    m: *const VmClassMeta,
    slots: *const *const c_char,
    count: u32,
) -> VmValue {
    let names = if slots.is_null() {
        &[]
    } else {
        slice::from_raw_parts(slots, count as usize)
    };
    let owned: Vec<String> = names.iter().map(|p| cstr(*p)).collect();
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::static_method_group(v, if m.is_null() { None } else { Some(&*m) }, &refs)
    })
}
#[no_mangle]
pub extern "C" fn tsp_index_get(v: VmValue, i: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::index_get(v, i))
}
#[no_mangle]
pub extern "C" fn tsp_index_set(v: VmValue, i: VmValue, x: VmValue) {
    c_abi_guard((), || object::index_set(v, i, x))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_enum_new(
    m: *const VmEnumMeta,
    variant: u32,
    n: u32,
    p: *const VmValue,
) -> VmValue {
    if m.is_null() {
        return VmValue::undefined();
    }
    c_abi_guard(VmValue::undefined(), || unsafe {
        object::enum_new(&*m, variant, vals(p, n))
    })
}
#[no_mangle]
pub extern "C" fn tsp_enum_tag(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::enum_tag(v))
}
#[no_mangle]
pub extern "C" fn tsp_enum_field(v: VmValue, i: u32) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::enum_field(v, i))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_array_new(n: u32, p: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::array_new(vals(p, n)))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_tuple_new(n: u32, p: *const VmValue, ro: bool) -> VmValue {
    c_abi_guard(VmValue::undefined(), || object::tuple_new(vals(p, n), ro))
}
#[no_mangle]
pub extern "C" fn tsp_for_in_keys(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || collections::for_in_keys(v))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_collection_method(
    v: VmValue,
    n: *const c_char,
    argc: u32,
    a: *mut VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        collections::call_collection_method(v, &cstr(n), vals(a, argc))
    })
}
#[no_mangle]
pub extern "C" fn tsp_map_new(n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || collections::map_new(vals(a, n)))
}
#[no_mangle]
pub extern "C" fn tsp_set_new(n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || collections::set_new(vals(a, n)))
}

#[no_mangle]
pub unsafe extern "C" fn tsp_std_builtin(name: *const c_char, call: CCallback) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        object::builtin_new_c(&cstr(name), call)
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_builtin_member(v: VmValue, n: *const c_char) -> VmValue {
    c_abi_guard(VmValue::undefined(), || stdlib::builtin_member(v, &cstr(n)))
}
#[no_mangle]
pub extern "C" fn tsp_console_info(n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || stdlib::console_info(vals(a, n)))
}
#[no_mangle]
pub extern "C" fn tsp_console_error(n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || stdlib::console_error(vals(a, n)))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_console_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        stdlib::console_call(&cstr(nm), vals(a, n))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_collections_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        collections::collections_builtin(&cstr(nm), vals(a, n))
    })
}

#[no_mangle]
pub extern "C" fn tsp_raise(v: VmValue) {
    error::raise(v)
}
#[no_mangle]
pub extern "C" fn tsp_dispose_chain(previous: VmValue, next: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        error::dispose_chain(previous, next)
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_std_error_new(name: *const c_char, message: *const c_char) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        error::std_error_new(&cstr(name), &cstr(message))
    })
}
#[no_mangle]
pub unsafe extern "C" fn tsp_error_init(
    target: VmValue,
    argc: u32,
    args: *const VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        error::error_init(target, vals(args, argc))
    })
}
#[no_mangle]
pub extern "C" fn tsp_error_pending() -> bool {
    error::error_pending()
}
#[no_mangle]
pub extern "C" fn tsp_try_take() -> VmResult {
    error::try_take()
}
#[no_mangle]
pub extern "C" fn tsp_await(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::await_value(v))
}
#[no_mangle]
pub extern "C" fn tsp_async_return(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::async_return(v))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_async_new(
    step: VmAsyncStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::async_new(AsyncStep::C(step), slots as usize, self_val)
    })
}
#[no_mangle]
pub extern "C" fn tsp_async_set_slot(task: VmValue, i: u32, x: VmValue) {
    c_abi_guard((), || async_rt::async_set_slot(task, i, x))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_async_suspend(frame: *mut VmAsyncFrame, awaited: VmValue) {
    c_abi_guard((), || {
        let task = abi::boundary::async_frame_task(frame);
        async_rt::async_suspend(task, awaited)
    })
}
#[no_mangle]
pub extern "C" fn tsp_async_start(task: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::async_start(task))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_async_gen_new(
    step: VmAsyncGenStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::async_gen_new(AsyncGenStep::C(step), slots as usize, self_val)
    })
}
#[no_mangle]
pub extern "C" fn tsp_async_gen_set_slot(generator: VmValue, i: u32, x: VmValue) {
    c_abi_guard((), || async_rt::async_gen_set_slot(generator, i, x))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_async_gen_suspend_await(
    frame: *mut VmAsyncGenFrame,
    awaited: VmValue,
) {
    c_abi_guard((), || {
        let generator = abi::boundary::async_gen_frame_generator(frame);
        async_rt::async_gen_suspend_await(generator, awaited)
    })
}
#[no_mangle]
pub extern "C" fn tsp_promise_resolved(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::promise_resolved(v))
}
#[no_mangle]
pub extern "C" fn tsp_promise_rejected(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::promise_rejected(v))
}
#[no_mangle]
pub extern "C" fn tsp_promise_pending() -> VmValue {
    c_abi_guard(VmValue::undefined(), async_rt::promise_new)
}
#[no_mangle]
pub extern "C" fn tsp_drain_microtasks() {
    c_abi_guard((), async_rt::drain_jobs)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_generator_new(
    step: VmGeneratorStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::generator_new(GeneratorStep::C(step), slots as usize, self_val)
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_new(
    step: VmGeneratorStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::effect_new(GeneratorStep::C(step), slots as usize, self_val)
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_async_new(
    step: VmGeneratorStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::effect_async_new(GeneratorStep::C(step), slots as usize, self_val)
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_generator_new(
    step: VmGeneratorStep,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::effect_generator_new(GeneratorStep::C(step), slots as usize, self_val)
    })
}

#[no_mangle]
pub extern "C" fn tsp_effect_is(value: VmValue) -> bool {
    async_rt::is_effect_frame(value)
}

/// Whether `value` is a pending-operation descriptor produced by stepping an
/// effectful generator.
#[no_mangle]
pub extern "C" fn tsp_effect_generator_pending_is(value: VmValue) -> bool {
    c_abi_guard(false, || async_rt::is_effect_generator_pending(value))
}

/// Extracts the `(effect_id, op, args)` operation tuple from a descriptor
/// returned by an effectful generator.
#[no_mangle]
pub extern "C" fn tsp_effect_generator_pending_unwrap(value: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::unwrap_effect_generator_pending(value)
    })
}

/// Steps an effect frame without exposing a user iterator result.
#[no_mangle]
pub unsafe extern "C" fn tsp_effect_next(
    value: VmValue,
    has_input: bool,
    input: VmValue,
    input_throw: bool,
    done: *mut bool,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let mut completed = false;
        let result = async_rt::effect_step(value, has_input, input, input_throw, &mut completed);
        if !done.is_null() {
            *done = completed;
        }
        result
    })
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_take_return(matched: *mut bool) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let value = async_rt::take_effect_return();
        if !matched.is_null() {
            *matched = value.is_some();
        }
        value.unwrap_or_else(VmValue::undefined)
    })
}

/// Removes a non-local effect control marker. Returns the return value for a
/// `return` marker (kind 1); break (2) and continue (3) report the target loop
/// id through `target_out`. Ordinary errors stay pending with kind 0.
#[no_mangle]
pub unsafe extern "C" fn tsp_effect_take_control(
    kind_out: *mut i32,
    target_out: *mut i32,
) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        let mut kind = 0i64;
        let mut target = 0i64;
        let value = async_rt::take_effect_control(&mut kind, &mut target);
        if !kind_out.is_null() {
            *kind_out = kind as i32;
        }
        if !target_out.is_null() {
            *target_out = target as i32;
        }
        value
    })
}

/// Consumes a break/continue marker whose target matches `expected` and
/// returns its kind (2 = break, 3 = continue), or 0 when the pending error is
/// not a matching jump marker.
#[no_mangle]
pub unsafe extern "C" fn tsp_effect_take_jump(expected: i32, kind_out: *mut i32) -> i32 {
    let kind = async_rt::take_effect_jump(expected as i64);
    if let Some(kind) = kind {
        if !kind_out.is_null() {
            *kind_out = kind as i32;
        }
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_marker_kind(value: VmValue) -> i32 {
    // `marker_kind` only inspects the value and never touches the pending
    // error channel.
    async_rt::marker_kind_public(value) as i32
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_control_int(value: VmValue, index: i32) -> i32 {
    async_rt::encoded_control_int(value, index as i64) as i32
}

#[no_mangle]
pub extern "C" fn tsp_effect_ctrl_new(kind: i32, target: i32, value: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::effect_control_new(kind as i64, target as i64, value)
    })
}

#[no_mangle]
pub extern "C" fn tsp_effect_ctrl_kind(value: VmValue) -> i32 {
    async_rt::effect_control_kind(value) as i32
}

#[no_mangle]
pub extern "C" fn tsp_effect_ctrl_target(value: VmValue) -> i32 {
    async_rt::effect_control_target(value) as i32
}

#[no_mangle]
pub extern "C" fn tsp_effect_ctrl_value(value: VmValue) -> VmValue {
    async_rt::effect_control_value(value)
}

#[no_mangle]
pub unsafe extern "C" fn tsp_effect_raise_jump(kind: i32, target: i32) {
    async_rt::raise_effect_jump(kind as i64, target as i64);
}

#[no_mangle]
pub extern "C" fn tsp_effect_raise_control(kind: i32, target: i32, value: VmValue) {
    c_abi_guard((), || {
        async_rt::raise_effect_control(kind as i64, target as i64, value)
    });
}

#[no_mangle]
pub extern "C" fn tsp_effect_run(value: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::effect_run(value))
}

#[no_mangle]
pub extern "C" fn tsp_effect_abort(value: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::generator_dispose(value))
}
#[no_mangle]
pub extern "C" fn tsp_generator_next(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::generator_next(v))
}
#[no_mangle]
pub extern "C" fn tsp_generator_dispose(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || async_rt::generator_dispose(v))
}
#[no_mangle]
pub extern "C" fn tsp_generator_iterator(v: VmValue) -> VmValue {
    c_abi_guard(VmValue::undefined(), || {
        async_rt::generator_member_get(v, "iterator")
    })
}
#[no_mangle]
pub extern "C" fn tsp_generator_set_slot(v: VmValue, i: u32, x: VmValue) {
    if let Some(id) = v.as_obj() {
        with_heap(|h| {
            let _ = h.with_object_mut(id, |o| {
                if let HeapObject::Generator(g) = o {
                    if let Some(slot) = g.slots.get_mut(i as usize) {
                        *slot = x;
                    }
                }
            });
        });
    }
}

#[no_mangle]
pub extern "C" fn tsp_gc_init() {
    with_runtime(|r| {
        r.heap.external_roots.clear();
    });
}
#[no_mangle]
pub extern "C" fn tsp_gc_collect() {
    super::gc_collect();
}
#[no_mangle]
pub unsafe extern "C" fn tsp_gc_push_roots(
    frame: *mut VmRootFrame,
    slots: *mut VmValue,
    count: usize,
) {
    if frame.is_null() {
        return;
    }
    if count == 0 {
        super::push_roots(&mut *frame, &mut []);
        return;
    }
    if slots.is_null() {
        return;
    }
    super::push_roots(&mut *frame, slice::from_raw_parts_mut(slots, count));
}
#[no_mangle]
pub unsafe extern "C" fn tsp_gc_pop_roots(frame: *mut VmRootFrame) {
    if frame.is_null() {
        return;
    }
    super::pop_roots(&mut *frame);
}
#[no_mangle]
pub unsafe extern "C" fn tsp_gc_add_root(slots: *mut VmValue, count: usize) {
    if count == 0 || slots.is_null() {
        return;
    }
    with_runtime(|r| r.heap.external_roots.push((slots, count)));
}
#[no_mangle]
pub unsafe extern "C" fn tsp_init_program(argc: i32, argv: *const *const c_char) {
    error::set_trap_hook(Some(c_trap));
    let args = if argv.is_null() {
        Vec::new()
    } else {
        slice::from_raw_parts(argv, argc.max(0) as usize)
            .iter()
            .map(|p| cstr(*p))
            .collect()
    };
    async_rt::init_program(&args);
}
#[no_mangle]
pub extern "C" fn tsp_finish_program() -> i32 {
    c_abi_guard(-1, || {
        let status = async_rt::finish_program();
        clear_transient_cstrs();
        status
    })
}
#[no_mangle]
pub extern "C" fn tsp_static_set(type_id: u32, index: u32, value: VmValue) {
    with_runtime(|r| {
        if let Some(c) = r.classes.get_mut(&type_id) {
            if let Some(v) = c.static_values.get_mut(index as usize) {
                *v = value;
            }
        }
    })
}
#[no_mangle]
pub extern "C" fn tsp_trap(msg: *const c_char) -> ! {
    error::trap(&cstr(msg))
}

// Metadata is defined explicitly to keep the symbols stable for C linkers.
macro_rules! meta {
    ($sym:ident, $arr:ident, $name:ident, $id:expr, [$($v:ident = $s:literal),+]) => {
        static $name: &[u8] = concat!(stringify!($name), "\0").as_bytes();
        $(static $v: &[u8] = concat!($s, "\0").as_bytes();)+
        static $arr: PtrArray<{meta!(@count $($v),+)}> = PtrArray([$($v.as_ptr().cast()),+]);
        #[no_mangle] pub static $sym: VmEnumMeta = VmEnumMeta {
            name: $name.as_ptr().cast(), type_id: $id,
            variant_names: $arr.0.as_ptr(), variant_count: meta!(@count $($v),+) as u32
        };
    };
    (@count $head:ident $(,$tail:ident)*) => { 1usize $(+ meta!(@count $tail))* };
}
#[repr(transparent)]
struct PtrArray<const N: usize>([*const c_char; N]);
unsafe impl<const N: usize> Sync for PtrArray<N> {}
meta!(
    tsp_iterator_result_meta,
    ITERATOR_RESULT_VARIANTS,
    ITERATOR_RESULT_NAME,
    stdlib::ITERATOR_RESULT,
    [ITERATOR_SUSPENDED = "Suspended", ITERATOR_DONE = "Done"]
);
meta!(
    tsp_std_json_value_meta,
    JSON_VALUE_VARIANTS,
    JSON_VALUE_NAME,
    stdlib::JSON_VALUE,
    [
        JSON_NULL = "Null",
        JSON_BOOL = "Bool",
        JSON_NUMBER = "Number",
        JSON_STRING = "String",
        JSON_ARRAY = "Array",
        JSON_OBJECT = "Object"
    ]
);
meta!(
    tsp_std_ordering_meta,
    ORDERING_VARIANTS,
    ORDERING_NAME,
    stdlib::ORDERING,
    [
        ORDERING_LESS = "Less",
        ORDERING_EQUAL = "Equal",
        ORDERING_GREATER = "Greater",
        ORDERING_UNORDERED = "Unordered"
    ]
);
meta!(
    tsp_std_month_meta,
    MONTH_VARIANTS,
    MONTH_NAME,
    stdlib::MONTH,
    [
        MONTH_JAN = "January",
        MONTH_FEB = "February",
        MONTH_MAR = "March",
        MONTH_APR = "April",
        MONTH_MAY = "May",
        MONTH_JUN = "June",
        MONTH_JUL = "July",
        MONTH_AUG = "August",
        MONTH_SEP = "September",
        MONTH_OCT = "October",
        MONTH_NOV = "November",
        MONTH_DEC = "December"
    ]
);
meta!(
    tsp_std_weekday_meta,
    WEEKDAY_VARIANTS,
    WEEKDAY_NAME,
    stdlib::WEEKDAY,
    [
        WEEKDAY_MON = "Monday",
        WEEKDAY_TUE = "Tuesday",
        WEEKDAY_WED = "Wednesday",
        WEEKDAY_THU = "Thursday",
        WEEKDAY_FRI = "Friday",
        WEEKDAY_SAT = "Saturday",
        WEEKDAY_SUN = "Sunday"
    ]
);
meta!(
    tsp_std_base64_alphabet_meta,
    BASE64_VARIANTS,
    BASE64_NAME,
    stdlib::BASE64_ALPHABET,
    [BASE64_STANDARD = "Standard", BASE64_URL = "Url"]
);
meta!(
    tsp_std_text_encoding_meta,
    TEXT_ENCODING_VARIANTS,
    TEXT_ENCODING_NAME,
    stdlib::TEXT_ENCODING,
    [TEXT_ENCODING_UTF8 = "Utf8"]
);
meta!(
    tsp_std_promise_settled_result_meta,
    SETTLED_VARIANTS,
    SETTLED_NAME,
    stdlib::PROMISE_SETTLED_RESULT,
    [
        SETTLED_FULFILLED = "Fulfilled",
        SETTLED_REJECTED = "Rejected"
    ]
);
meta!(
    tsp_std_settle_mode_meta,
    SETTLE_VARIANTS,
    SETTLE_NAME,
    stdlib::SETTLE_MODE,
    [SETTLE_FAIL_FAST = "FailFast", SETTLE_ALL = "AllSettled"]
);
