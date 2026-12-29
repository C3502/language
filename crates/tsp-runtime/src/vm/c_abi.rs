//! C ABI for the handle-GC VM.
//!
//! This is intentionally a very small translation layer: generated C only
//! sees opaque 16-byte values, while all object ownership and dispatch remain
//! in the safe Rust VM.
#![allow(clippy::missing_safety_doc, clippy::missing_transmute_annotations)]

use std::ffi::{c_char, CStr, CString};
use std::slice;

use super::abi::{VmClassMeta, VmEnumMeta, VmFn, VmResult, VmRootFrame, VmValue};
use super::async_rt::{self, GeneratorStep, VmGeneratorFrame};
use super::collections;
use super::error;
use super::heap::HeapObject;
use super::object;
use super::primitive;
use super::stdlib;
use super::{with_heap, with_runtime};

type CCallback = extern "C" fn(*const c_char, u32, *const VmValue) -> VmValue;

fn c_trap(message: &str) -> ! {
    eprintln!("Trap: {message}");
    std::process::exit(1)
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

#[no_mangle]
pub extern "C" fn tsp_iadd(a: VmValue, b: VmValue) -> VmValue {
    primitive::iadd(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_isub(a: VmValue, b: VmValue) -> VmValue {
    primitive::isub(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_imul(a: VmValue, b: VmValue) -> VmValue {
    primitive::imul(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_idiv(a: VmValue, b: VmValue) -> VmValue {
    primitive::idiv(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_irem(a: VmValue, b: VmValue) -> VmValue {
    primitive::irem(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_ipow(a: VmValue, b: VmValue) -> VmValue {
    primitive::ipow(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_ineg(a: VmValue) -> VmValue {
    primitive::ineg(a)
}
#[no_mangle]
pub extern "C" fn tsp_bitand(a: VmValue, b: VmValue) -> VmValue {
    primitive::bitand(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_bitor(a: VmValue, b: VmValue) -> VmValue {
    primitive::bitor(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_bitxor(a: VmValue, b: VmValue) -> VmValue {
    primitive::bitxor(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_bitnot(a: VmValue) -> VmValue {
    primitive::bitnot(a)
}
#[no_mangle]
pub extern "C" fn tsp_shl(a: VmValue, b: VmValue) -> VmValue {
    primitive::shl(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_shr(a: VmValue, b: VmValue) -> VmValue {
    primitive::shr(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_ushr(a: VmValue, b: VmValue) -> VmValue {
    primitive::ushr(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fadd(a: VmValue, b: VmValue) -> VmValue {
    primitive::fadd(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fsub(a: VmValue, b: VmValue) -> VmValue {
    primitive::fsub(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fmul(a: VmValue, b: VmValue) -> VmValue {
    primitive::fmul(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fdiv(a: VmValue, b: VmValue) -> VmValue {
    primitive::fdiv(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_frem(a: VmValue, b: VmValue) -> VmValue {
    primitive::frem(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fpow(a: VmValue, b: VmValue) -> VmValue {
    primitive::fpow(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_fneg(a: VmValue) -> VmValue {
    primitive::fneg(a)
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
    primitive::lt(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_le(a: VmValue, b: VmValue) -> VmValue {
    primitive::le(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_gt(a: VmValue, b: VmValue) -> VmValue {
    primitive::gt(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_ge(a: VmValue, b: VmValue) -> VmValue {
    primitive::ge(a, b)
}

#[no_mangle]
pub unsafe extern "C" fn tsp_instanceof(v: VmValue, d: *const super::abi::VmTypeDesc) -> bool {
    object::instanceof(v, &*d)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_checked_cast(v: VmValue, d: *const super::abi::VmTypeDesc) -> VmValue {
    object::checked_cast(v, &*d)
}
#[no_mangle]
pub extern "C" fn tsp_to_string(a: VmValue) -> VmValue {
    primitive::to_string(a)
}
#[no_mangle]
pub extern "C" fn tsp_str_from_literal(p: *const c_char, n: usize) -> VmValue {
    let bytes = if p.is_null() {
        &[]
    } else {
        unsafe { slice::from_raw_parts(p.cast::<u8>(), n) }
    };
    primitive::str_from_bytes(bytes)
}
#[no_mangle]
pub extern "C" fn tsp_str_from_cstr(p: *const c_char) -> VmValue {
    primitive::str_from_str(&cstr(p))
}
#[no_mangle]
pub extern "C" fn tsp_str_concat(a: VmValue, b: VmValue) -> VmValue {
    primitive::str_concat(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_str_eq(a: VmValue, b: VmValue) -> bool {
    primitive::str_eq(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_str_cmp(a: VmValue, b: VmValue) -> i32 {
    primitive::str_cmp(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_str_index(a: VmValue, b: VmValue) -> VmValue {
    primitive::str_index(a, b)
}
#[no_mangle]
pub extern "C" fn tsp_str_slice_units(a: VmValue, s: i64, e: i64) -> VmValue {
    primitive::str_slice_units(a, s, e)
}
#[no_mangle]
pub extern "C" fn tsp_str_code_point_count(a: VmValue) -> usize {
    primitive::str_code_point_count(a)
}
#[no_mangle]
pub extern "C" fn tsp_str_char_code_at(a: VmValue, i: i64) -> bool {
    primitive::str_char_code_at(a, i).is_some()
}
#[no_mangle]
pub extern "C" fn tsp_value_to_cstr(a: VmValue) -> *const c_char {
    let text = primitive::value_to_string(a);
    let c = CString::new(text).unwrap_or_default();
    Box::leak(c.into_boxed_c_str()).as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn tsp_register_class_meta(meta: *const VmClassMeta) -> u32 {
    object::register_class_meta(&*meta)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_obj_new(meta: *const VmClassMeta) -> VmValue {
    object::obj_new(&*meta)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_class_new(meta: *const VmClassMeta) -> VmValue {
    object::class_new(&*meta)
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
    primitive::is_obj_kind(value, unsafe { std::mem::transmute(kind) })
}
#[no_mangle]
pub extern "C" fn tsp_box_new(v: VmValue) -> VmValue {
    object::box_new(v)
}
#[no_mangle]
pub extern "C" fn tsp_box_get(v: VmValue) -> VmValue {
    object::box_get(v)
}
#[no_mangle]
pub extern "C" fn tsp_box_set(v: VmValue, n: VmValue) {
    object::box_set(v, n)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_closure_new(f: VmFn, n: u32, caps: *const VmValue) -> VmValue {
    object::closure_new(f, vals(caps, n))
}
#[no_mangle]
pub extern "C" fn tsp_closure_capture(v: VmValue, i: u32) -> VmValue {
    object::closure_capture(v, i)
}
#[no_mangle]
pub extern "C" fn tsp_call_value(v: VmValue, n: u32, a: *const VmValue) -> VmValue {
    object::call_value(v, vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_method(
    v: VmValue,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    object::call_method(v, &cstr(name), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_super_method(
    v: VmValue,
    meta: *const VmClassMeta,
    name: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    object::call_super_method(v, &*meta, &cstr(name), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_get(v: VmValue, n: *const c_char) -> VmValue {
    object::member_get(v, &cstr(n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_set(v: VmValue, n: *const c_char, x: VmValue) {
    object::member_set(v, &cstr(n), x)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_get_super(
    v: VmValue,
    m: *const VmClassMeta,
    n: *const c_char,
) -> VmValue {
    object::member_get_super(v, &*m, &cstr(n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_member_set_super(
    v: VmValue,
    m: *const VmClassMeta,
    n: *const c_char,
    x: VmValue,
) {
    object::member_set_super(v, &*m, &cstr(n), x)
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
    object::method_group(v, if m.is_null() { None } else { Some(&*m) }, &refs)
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
    object::static_method_group(v, if m.is_null() { None } else { Some(&*m) }, &refs)
}
#[no_mangle]
pub extern "C" fn tsp_index_get(v: VmValue, i: VmValue) -> VmValue {
    object::index_get(v, i)
}
#[no_mangle]
pub extern "C" fn tsp_index_set(v: VmValue, i: VmValue, x: VmValue) {
    object::index_set(v, i, x)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_enum_new(
    m: *const VmEnumMeta,
    variant: u32,
    n: u32,
    p: *const VmValue,
) -> VmValue {
    object::enum_new(&*m, variant, vals(p, n))
}
#[no_mangle]
pub extern "C" fn tsp_enum_tag(v: VmValue) -> VmValue {
    object::enum_tag(v)
}
#[no_mangle]
pub extern "C" fn tsp_enum_field(v: VmValue, i: u32) -> VmValue {
    object::enum_field(v, i)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_array_new(n: u32, p: *const VmValue) -> VmValue {
    object::array_new(vals(p, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_tuple_new(n: u32, p: *const VmValue, ro: bool) -> VmValue {
    object::tuple_new(vals(p, n), ro)
}
#[no_mangle]
pub extern "C" fn tsp_for_in_keys(v: VmValue) -> VmValue {
    collections::for_in_keys(v)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_collection_method(
    v: VmValue,
    n: *const c_char,
    argc: u32,
    a: *mut VmValue,
) -> VmValue {
    collections::call_collection_method(v, &cstr(n), vals(a, argc))
}
#[no_mangle]
pub extern "C" fn tsp_map_new(n: u32, a: *const VmValue) -> VmValue {
    collections::map_new(vals(a, n))
}
#[no_mangle]
pub extern "C" fn tsp_set_new(n: u32, a: *const VmValue) -> VmValue {
    collections::set_new(vals(a, n))
}

#[no_mangle]
pub unsafe extern "C" fn tsp_std_builtin(name: *const c_char, call: CCallback) -> VmValue {
    object::builtin_new_c(&cstr(name), call)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_builtin_member(v: VmValue, n: *const c_char) -> VmValue {
    stdlib::builtin_member(v, &cstr(n))
}
fn call_builtin(name: &str, a: &[VmValue]) -> VmValue {
    if name == "Console.info" {
        return stdlib::console_info(a);
    }
    if name == "Console.error" {
        return stdlib::console_error(a);
    }
    if name == "Console.warn" {
        return stdlib::console_error(a);
    }
    if name.starts_with("Math.") {
        return stdlib::math_call(name, a);
    }
    if name.starts_with("Process.") {
        return stdlib::process_call(name, a);
    }
    if name.starts_with("Date.") {
        return stdlib::date_builtin(name, a);
    }
    if name.starts_with("Timer.") {
        return stdlib::timers_builtin(name, a);
    }
    if name.starts_with("Promise.") {
        return stdlib::promise_builtin(name, a);
    }
    if name.starts_with("Json.") {
        return stdlib::call_json_builtin(name, a);
    }
    if name.starts_with("RegExp.") {
        return stdlib::call_regexp_builtin(name, a);
    }
    if name.starts_with("Collections.") {
        return stdlib::collections_builtin(name, a);
    }
    if name.starts_with("Encoding.") {
        return stdlib::encoding_builtin(name, a);
    }
    if name.starts_with("Int.")
        || name.starts_with("Float.")
        || name.starts_with("String.")
        || name.starts_with("Error.")
    {
        return stdlib::primitive_builtin(name, a);
    }
    if name == "Error" {
        return error::std_error_create(a);
    }
    stdlib::primitive_builtin(name, a)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_builtin_name(
    name: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    call_builtin(&cstr(name), vals(a, n))
}
#[no_mangle]
pub extern "C" fn tsp_console_info(n: u32, a: *const VmValue) -> VmValue {
    stdlib::console_info(vals(a, n))
}
#[no_mangle]
pub extern "C" fn tsp_console_error(n: u32, a: *const VmValue) -> VmValue {
    stdlib::console_error(vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_console_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    stdlib::console_call(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_math_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    stdlib::math_call(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub extern "C" fn tsp_process_call(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    let name = cstr(nm);
    if name == "Process.getCurrentProcess" {
        return object::builtin_new_c("Process", tsp_process_call);
    }
    stdlib::process_call(&name, vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_primitive_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::primitive_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_collections_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::collections_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_json_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::call_json_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_call_regexp_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::call_regexp_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_date_builtin(nm: *const c_char, n: u32, a: *const VmValue) -> VmValue {
    stdlib::date_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_encoding_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::encoding_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_timers_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::timers_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_promise_builtin(
    nm: *const c_char,
    n: u32,
    a: *const VmValue,
) -> VmValue {
    stdlib::promise_builtin(&cstr(nm), vals(a, n))
}
#[no_mangle]
pub unsafe extern "C" fn tsp_regexp_literal(
    p: *const c_char,
    n: usize,
    f: *const c_char,
) -> VmValue {
    let pattern = if p.is_null() {
        String::new()
    } else {
        String::from_utf8_lossy(slice::from_raw_parts(p.cast(), n)).into_owned()
    };
    stdlib::call_regexp_builtin(
        "RegExp.literal",
        &[
            primitive::str_from_str(&pattern),
            primitive::str_from_str(&cstr(f)),
        ],
    )
}

#[no_mangle]
pub extern "C" fn tsp_raise(v: VmValue) {
    error::raise(v)
}
#[no_mangle]
pub unsafe extern "C" fn tsp_std_error_new(name: *const c_char, message: *const c_char) -> VmValue {
    error::std_error_new(&cstr(name), &cstr(message))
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
    async_rt::await_value(v)
}
#[no_mangle]
pub extern "C" fn tsp_async_return(v: VmValue) -> VmValue {
    async_rt::async_return(v)
}
#[no_mangle]
pub extern "C" fn tsp_promise_resolved(v: VmValue) -> VmValue {
    async_rt::promise_resolved(v)
}
#[no_mangle]
pub extern "C" fn tsp_promise_rejected(v: VmValue) -> VmValue {
    async_rt::promise_rejected(v)
}
#[no_mangle]
pub extern "C" fn tsp_promise_pending() -> VmValue {
    async_rt::promise_new()
}
#[no_mangle]
pub extern "C" fn tsp_drain_microtasks() {
    async_rt::drain_jobs()
}
#[no_mangle]
pub extern "C" fn tsp_step_timer_jobs() -> bool {
    async_rt::step_timer_jobs()
}

#[no_mangle]
pub unsafe extern "C" fn tsp_generator_new(
    step: extern "C" fn(*mut VmGeneratorFrame, *mut bool) -> VmValue,
    slots: u32,
    self_val: VmValue,
) -> VmValue {
    let step: GeneratorStep = std::mem::transmute(step);
    async_rt::generator_new(step, slots as usize, self_val)
}
#[no_mangle]
pub extern "C" fn tsp_generator_next(v: VmValue) -> VmValue {
    async_rt::generator_next(v)
}
#[no_mangle]
pub extern "C" fn tsp_generator_dispose(v: VmValue) -> VmValue {
    async_rt::generator_dispose(v)
}
#[no_mangle]
pub extern "C" fn tsp_generator_iterator(v: VmValue) -> VmValue {
    async_rt::generator_member_get(v, "iterator")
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
    super::push_roots(&mut *frame, slice::from_raw_parts_mut(slots, count));
}
#[no_mangle]
pub unsafe extern "C" fn tsp_gc_pop_roots(frame: *mut VmRootFrame) {
    super::pop_roots(&mut *frame);
}
#[no_mangle]
pub unsafe extern "C" fn tsp_gc_add_root(slots: *mut VmValue, count: usize) {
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
    async_rt::finish_program()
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
