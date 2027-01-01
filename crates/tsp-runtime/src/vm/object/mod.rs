//! Object, class, method, closure, enum, indexing, and type dispatch.
#![allow(unused_imports)]

use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::abi::{self, VmClassMeta, VmEnumMeta, VmFn, VmObjKind, VmTypeDesc, VmTypeKind, VmValue};
use super::error::trap;
use super::heap::{
    HeapObject, RootGuard, VmArray, VmBoundMethod, VmBox, VmClass, VmClosure, VmEnum, VmField,
    VmMethodGroup, VmObject,
};
use super::{
    alloc_object, with_heap, with_runtime, ClassMeta, EnumMetaInfo, FieldMeta, MethodMeta,
    VmBuiltinFn,
};

pub fn array_new(items: &[VmValue]) -> VmValue {
    let _roots = RootGuard::new_many(items);
    alloc_object(HeapObject::Array(VmArray {
        items: items.to_vec(),
        regexp_match: false,
        regexp_index: i64::MIN,
        regexp_input: VmValue::undefined(),
        regexp_groups: VmValue::undefined(),
        regexp_indices: VmValue::undefined(),
    }))
}

pub fn tuple_new(items: &[VmValue], is_readonly: bool) -> VmValue {
    let _roots = RootGuard::new_many(items);
    alloc_object(HeapObject::Tuple(super::heap::VmTuple {
        items: items.to_vec(),
        is_readonly,
    }))
}

pub fn enum_new(meta: &VmEnumMeta, variant: u32, payload: &[VmValue]) -> VmValue {
    let meta_id = register_enum_meta(meta);
    if variant >= meta.variant_count {
        trap("invalid enum variant");
    }
    let _roots = RootGuard::new_many(payload);
    alloc_object(HeapObject::Enum(VmEnum {
        meta_id,
        variant,
        payload: payload.to_vec(),
    }))
}

pub fn enum_tag(value: VmValue) -> VmValue {
    match object_snapshot(value) {
        Some(HeapObject::Enum(enumeration)) => VmValue::int(enumeration.variant as i64),
        _ => trap("expected an enum value"),
    }
}

pub fn enum_field(value: VmValue, index: u32) -> VmValue {
    match object_snapshot(value) {
        Some(HeapObject::Enum(enumeration)) => enumeration
            .payload
            .get(index as usize)
            .copied()
            .unwrap_or_else(VmValue::undefined),
        _ => trap("expected an enum value"),
    }
}

pub fn closure_new(function: VmFn, captures: &[VmValue]) -> VmValue {
    let fn_index = register_function(function);
    let _roots = RootGuard::new_many(captures);
    alloc_object(HeapObject::Closure(VmClosure {
        fn_index,
        captures: captures.to_vec(),
    }))
}

pub fn closure_capture(closure: VmValue, index: u32) -> VmValue {
    match object_snapshot(closure) {
        Some(HeapObject::Closure(closure)) => closure
            .captures
            .get(index as usize)
            .copied()
            .unwrap_or_else(VmValue::undefined),
        _ => trap("expected a closure"),
    }
}

pub fn box_new(initial: VmValue) -> VmValue {
    let _root = RootGuard::new(initial);
    alloc_object(HeapObject::Box(VmBox { value: initial }))
}

pub fn box_get(value: VmValue) -> VmValue {
    match object_snapshot(value) {
        Some(HeapObject::Box(box_value)) => box_value.value,
        _ => trap("expected a capture box"),
    }
}

pub fn box_set(value: VmValue, new_value: VmValue) {
    let id = value
        .as_obj()
        .filter(|_| matches!(object_snapshot(value), Some(HeapObject::Box(_))))
        .unwrap_or_else(|| trap("expected a capture box"));
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Box(box_value) = object {
                box_value.value = new_value;
            }
        });
    });
}

fn cached_bound_method(
    receiver: VmValue,
    name: Option<&str>,
    start_meta_id: u32,
    slots: Option<&[String]>,
    is_static: bool,
) -> Option<VmValue> {
    let receiver_id = receiver.as_obj()?;
    let Some(HeapObject::Object(object)) = object_snapshot(receiver) else {
        return None;
    };
    for bound_id in object.bound_cache {
        let Some(bound) = with_heap(|heap| heap.object(bound_id).cloned()) else {
            continue;
        };
        let matches = match (name, slots, bound) {
            (Some(name), None, HeapObject::BoundMethod(bound)) => {
                bound.receiver == receiver
                    && bound.name == name
                    && bound.start_meta_id == start_meta_id
                    && bound.is_static == is_static
            }
            (None, Some(slots), HeapObject::MethodGroup(group)) => {
                group.receiver == receiver
                    && group.start_meta_id == start_meta_id
                    && group.is_static == is_static
                    && group.slots == slots
            }
            _ => false,
        };
        if matches {
            return Some(VmValue::obj(bound_id));
        }
    }
    let _ = receiver_id;
    None
}

fn bind_method(
    receiver: VmValue,
    name: Option<&str>,
    base: Option<&VmClassMeta>,
    slots: Option<&[&str]>,
    is_static: bool,
) -> VmValue {
    let start_meta_id = base.map_or(0, register_class_meta);
    let owned_slots = slots.map(|slots| {
        slots
            .iter()
            .map(|slot| (*slot).to_owned())
            .collect::<Vec<_>>()
    });
    bind_method_id(
        receiver,
        name,
        start_meta_id,
        owned_slots.as_deref(),
        is_static,
    )
}

fn bind_method_id(
    receiver: VmValue,
    name: Option<&str>,
    start_meta_id: u32,
    slots: Option<&[String]>,
    is_static: bool,
) -> VmValue {
    if let Some(cached) = cached_bound_method(receiver, name, start_meta_id, slots, is_static) {
        return cached;
    }
    let _root = RootGuard::new(receiver);
    let value = match (name, slots) {
        (Some(name), None) => alloc_object(HeapObject::BoundMethod(VmBoundMethod {
            receiver,
            name: name.to_owned(),
            start_meta_id,
            is_static,
        })),
        (None, Some(slots)) => alloc_object(HeapObject::MethodGroup(VmMethodGroup {
            receiver,
            start_meta_id,
            slots: slots.to_vec(),
            is_static,
        })),
        _ => trap("invalid method binding"),
    };
    if let Some(receiver_id) = receiver.as_obj() {
        let _ = with_heap(|heap| {
            heap.with_object_mut(receiver_id, |object| {
                if let HeapObject::Object(object) = object {
                    if !object
                        .bound_cache
                        .contains(&value.as_obj().expect("bound handle"))
                    {
                        object
                            .bound_cache
                            .push(value.as_obj().expect("bound handle"));
                    }
                }
            })
        });
    }
    value
}

/// Register and allocate a safe Rust builtin object.
pub fn builtin_new(name: &str, function: VmBuiltinFn) -> VmValue {
    let fn_index = with_runtime(|runtime| runtime.register_builtin(function));
    alloc_object(HeapObject::Builtin(super::heap::VmBuiltin {
        fn_index,
        c_call: None,
        name: name.to_owned(),
        member: None,
    }))
}

pub fn builtin_new_c(
    name: &str,
    function: extern "C" fn(*const std::ffi::c_char, u32, *const VmValue) -> VmValue,
) -> VmValue {
    alloc_object(HeapObject::Builtin(super::heap::VmBuiltin {
        fn_index: 0,
        c_call: Some(function),
        name: name.to_owned(),
        member: None,
    }))
}

pub fn bound_method(receiver: VmValue, name: &str) -> VmValue {
    bind_method(receiver, Some(name), None, None, false)
}

pub fn method_group(receiver: VmValue, base: Option<&VmClassMeta>, slots: &[&str]) -> VmValue {
    if receiver.is_nullish() {
        trap("cannot bind a method of null or undefined");
    }
    bind_method(receiver, None, base, Some(slots), false)
}

pub fn static_method_group(
    receiver: VmValue,
    base: Option<&VmClassMeta>,
    slots: &[&str],
) -> VmValue {
    if receiver.is_nullish() {
        trap("cannot bind a method of null or undefined");
    }
    bind_method(receiver, None, base, Some(slots), true)
}

/// Type-specific hooks installed lazily by optional runtime modules.
pub type OptionalMemberGet = fn(VmValue, &str) -> VmValue;
pub type OptionalMemberSet = fn(VmValue, &str, VmValue);
pub type OptionalCallMethod = fn(VmValue, &str, &[VmValue]) -> VmValue;
pub type OptionalMatchAllNext = fn(VmValue, VmValue) -> VmValue;

#[derive(Clone, Copy)]
pub struct OptionalTypeHooks {
    pub member_get: Option<OptionalMemberGet>,
    pub member_set: Option<OptionalMemberSet>,
    pub call_method: Option<OptionalCallMethod>,
}

static DATE_HOOKS: OnceLock<OptionalTypeHooks> = OnceLock::new();
static REGEXP_HOOKS: OnceLock<OptionalTypeHooks> = OnceLock::new();
static PROMISE_HOOKS: OnceLock<OptionalTypeHooks> = OnceLock::new();
static TIMER_HOOKS: OnceLock<OptionalTypeHooks> = OnceLock::new();
static GENERATOR_HOOKS: OnceLock<OptionalTypeHooks> = OnceLock::new();
static REGEXP_MATCH_ALL: OnceLock<OptionalMatchAllNext> = OnceLock::new();
static ABORT_SIGNAL_HOOK: OnceLock<OptionalCallMethod> = OnceLock::new();

pub fn install_date_hooks(member_get: OptionalMemberGet, call_method: OptionalCallMethod) {
    let _ = DATE_HOOKS.set(OptionalTypeHooks {
        member_get: Some(member_get),
        member_set: None,
        call_method: Some(call_method),
    });
}

pub fn install_regexp_hooks(
    member_get: OptionalMemberGet,
    member_set: OptionalMemberSet,
    call_method: OptionalCallMethod,
    match_all_next: OptionalMatchAllNext,
) {
    let _ = REGEXP_MATCH_ALL.set(match_all_next);
    let _ = REGEXP_HOOKS.set(OptionalTypeHooks {
        member_get: Some(member_get),
        member_set: Some(member_set),
        call_method: Some(call_method),
    });
}

pub fn regexp_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match REGEXP_HOOKS.get().and_then(|hooks| hooks.call_method) {
        Some(hook) => hook(receiver, name, args),
        None => trap(&format!("method not found: {name}")),
    }
}

pub fn regexp_match_all_next(source: VmValue, regexp: VmValue) -> VmValue {
    match REGEXP_MATCH_ALL.get() {
        Some(hook) => hook(source, regexp),
        None => trap("RegExp iterator is unavailable"),
    }
}

pub fn install_promise_hooks(member_get: OptionalMemberGet, call_method: OptionalCallMethod) {
    let _ = PROMISE_HOOKS.set(OptionalTypeHooks {
        member_get: Some(member_get),
        member_set: None,
        call_method: Some(call_method),
    });
}

pub fn install_timer_hooks(member_get: OptionalMemberGet, call_method: OptionalCallMethod) {
    let _ = TIMER_HOOKS.set(OptionalTypeHooks {
        member_get: Some(member_get),
        member_set: None,
        call_method: Some(call_method),
    });
}

pub fn install_generator_hooks(member_get: OptionalMemberGet, call_method: OptionalCallMethod) {
    let _ = GENERATOR_HOOKS.set(OptionalTypeHooks {
        member_get: Some(member_get),
        member_set: None,
        call_method: Some(call_method),
    });
}

pub fn install_abort_signal_hook(call_method: OptionalCallMethod) {
    let _ = ABORT_SIGNAL_HOOK.set(call_method);
}

pub fn member_get(value: VmValue, name: &str) -> VmValue {
    if value.is_nullish() {
        trap("cannot read a member of null or undefined");
    }
    if value.is_int() || value.is_float() || value.is_bool() {
        return super::stdlib::primitive_member_get(value, name);
    }
    if name == "__tsp_for_in_keys" {
        return super::collections::for_in_keys(value);
    }
    let Some(object) = object_snapshot(value) else {
        return VmValue::undefined();
    };
    match object {
        HeapObject::Object(object) => {
            if let Some(index) = find_object_field(&object, name) {
                return object.fields[index].value;
            }
            if let Some(getter) = accessor(object.meta_id, "get_", name, 0, false) {
                return invoke_fn(getter.fn_index, value, &[]);
            }
            if has_method(object.meta_id, name, false) {
                return bound_method(value, name);
            }
            VmValue::undefined()
        }
        HeapObject::Class(class_value) => {
            if let Some(index) = find_class_field(&class_value, name) {
                return class_value.fields[index].value;
            }
            if let Some(index) = find_own_static_field(class_value.meta_id, name) {
                return static_value(class_value.meta_id, index);
            }
            if has_method(class_value.meta_id, name, true)
                && class_meta(class_value.meta_id).is_some_and(|meta| {
                    meta.static_methods.iter().any(|method| method.name == name)
                })
            {
                return bind_method_id(value, Some(name), class_value.meta_id, None, true);
            }
            if let Some(getter) = accessor(class_value.meta_id, "get_", name, 0, true) {
                return invoke_fn(getter.fn_index, value, &[]);
            }
            if let Some((owner, index)) = find_static_field(class_value.meta_id, name) {
                return static_value(owner, index);
            }
            if let Some(owner) = meta_chain(class_value.meta_id)
                .into_iter()
                .find(|meta| meta.static_methods.iter().any(|method| method.name == name))
            {
                return bind_method_id(value, Some(name), owner.type_id, None, true);
            }
            VmValue::undefined()
        }
        HeapObject::Builtin(builtin) => {
            if builtin.member.is_some() {
                trap(&format!("nested builtin member not supported: {name}"));
            }
            let fn_index = builtin.fn_index;
            alloc_object(HeapObject::Builtin(super::heap::VmBuiltin {
                fn_index,
                c_call: builtin.c_call,
                name: builtin.name,
                member: Some(name.to_owned()),
            }))
        }
        HeapObject::String(string) if name == "length" => VmValue::int(string.utf16_len as i64),
        HeapObject::String(_) => super::stdlib::string_member_get(value, name),
        HeapObject::Date(_) => DATE_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::Array(array) => {
            if name == "length" {
                return VmValue::int(array.items.len() as i64);
            }
            if array.regexp_match {
                if array.regexp_index == i64::MIN {
                    if name == "groups" {
                        return array.regexp_groups;
                    }
                    if matches!(name, "index" | "input" | "indices") {
                        return VmValue::undefined();
                    }
                } else {
                    match name {
                        "index" => return VmValue::int(array.regexp_index),
                        "input" => return array.regexp_input,
                        "groups" => return array.regexp_groups,
                        "indices" => return array.regexp_indices,
                        _ => {}
                    }
                }
            }
            bound_method(value, name)
        }
        HeapObject::Tuple(tuple) if name == "length" => VmValue::int(tuple.items.len() as i64),
        HeapObject::Map(map) if name == "size" => VmValue::int(map.size as i64),
        HeapObject::Set(set) if name == "size" => VmValue::int(set.size as i64),
        HeapObject::Iterator(_) => bound_method(value, name),
        HeapObject::Generator(_) => GENERATOR_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::AsyncGenerator(_) => GENERATOR_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::Promise(_) => PROMISE_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::AbortController(controller) if name == "signal" => {
            VmValue::obj(controller.signal)
        }
        HeapObject::AbortSignal(signal) => match name {
            "aborted" => VmValue::bool(signal.aborted),
            "reason" => signal.reason,
            _ => bound_method(value, name),
        },
        HeapObject::Timer(timer) if name == "active" => VmValue::bool(timer.active),
        HeapObject::Timer(_) => TIMER_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::RegExp(_) => REGEXP_HOOKS
            .get()
            .and_then(|hooks| hooks.member_get)
            .map_or_else(|| bound_method(value, name), |hook| hook(value, name)),
        HeapObject::Error(error) => match name {
            "name" => error.name,
            "message" => error.message,
            "cause" => error.cause,
            "stack" => error.stack,
            "errors" => error.errors,
            _ => super::stdlib::error_member_get(value, name),
        },
        _ => bound_method(value, name),
    }
}

pub fn call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    if receiver.is_nullish() {
        trap("cannot call a method on null or undefined");
    }
    if receiver.is_int() || receiver.is_float() || receiver.is_bool() {
        return super::stdlib::primitive_call_method(receiver, name, args);
    }
    if name == "__tsp_dispose_if_present" {
        let _receiver_root = RootGuard::new(receiver);
        let Some(object) = object_snapshot(receiver) else {
            return VmValue::undefined();
        };
        return match object {
            HeapObject::Object(object) => {
                if let Some(index) = find_object_field(&object, "dispose") {
                    call_value(object.fields[index].value, &[])
                } else if let Some(method) = find_method(object.meta_id, "dispose", 0, false) {
                    invoke_fn(method.fn_index, receiver, &[])
                } else {
                    VmValue::undefined()
                }
            }
            HeapObject::Generator(_) => super::async_rt::generator_dispose(receiver),
            HeapObject::AsyncGenerator(_) => super::async_rt::async_gen_dispose(receiver),
            HeapObject::Timer(_) => {
                super::async_rt::timer_dispose(receiver);
                VmValue::undefined()
            }
            HeapObject::AbortController(_) => {
                super::async_rt::abort_controller_abort(receiver, VmValue::undefined());
                VmValue::undefined()
            }
            HeapObject::AbortListener(_) => {
                super::async_rt::abort_listener_dispose(receiver);
                VmValue::undefined()
            }
            _ => VmValue::undefined(),
        };
    }
    if name == "__tsp_for_in_keys" {
        return super::collections::for_in_keys(receiver);
    }
    let Some(object) = object_snapshot(receiver) else {
        trap(&format!("method not found: {name}"));
    };
    match object {
        HeapObject::Object(object) => {
            if let Some(index) = find_object_field(&object, name) {
                let callee = object.fields[index].value;
                return call_value(callee, args);
            }
            if let Some(method) = find_method(object.meta_id, name, args.len(), false) {
                return invoke_fn(method.fn_index, receiver, args);
            }
            if meta_is_error(object.meta_id) {
                if name == "toString" {
                    return super::primitive::to_string(receiver);
                }
                if name == "equals" && args.len() == 1 {
                    return VmValue::bool(super::primitive::eq(receiver, args[0]));
                }
            }
            trap(&format!("method not found: {name}"))
        }
        HeapObject::Class(class_value) => {
            if let Some(index) = find_class_field(&class_value, name) {
                return call_value(class_value.fields[index].value, args);
            }
            if let Some((owner, index)) = find_static_field(class_value.meta_id, name) {
                return call_value(static_value(owner, index), args);
            }
            let method = find_method(class_value.meta_id, name, args.len(), true)
                .unwrap_or_else(|| trap(&format!("static method not found: {name}")));
            invoke_fn(method.fn_index, receiver, args)
        }
        HeapObject::Builtin(builtin) => {
            let mut full_name = builtin.name;
            if let Some(member) = builtin.member {
                full_name.push('.');
                full_name.push_str(&member);
            }
            full_name.push('.');
            full_name.push_str(name);
            let mut rooted = Vec::with_capacity(args.len() + 1);
            rooted.push(receiver);
            rooted.extend_from_slice(args);
            let _roots = RootGuard::new_many(&rooted);
            if let Some(function) = builtin.c_call {
                let cname = std::ffi::CString::new(full_name).unwrap_or_default();
                function(cname.as_ptr(), args.len() as u32, args.as_ptr())
            } else {
                let function = with_runtime(|runtime| runtime.builtin(builtin.fn_index))
                    .unwrap_or_else(|| trap("invalid VM builtin handle"));
                function(&full_name, args)
            }
        }
        HeapObject::RegExp(_) => {
            if name == "equals" && args.len() == 1 {
                VmValue::bool(super::primitive::eq(receiver, args[0]))
            } else {
                regexp_call_method(receiver, name, args)
            }
        }
        HeapObject::Date(_) => match DATE_HOOKS.get().and_then(|hooks| hooks.call_method) {
            Some(hook) => hook(receiver, name, args),
            None => trap(&format!("method not found: {name}")),
        },
        HeapObject::String(_) => super::stdlib::string_call_method(receiver, name, args),
        HeapObject::Error(_) => super::stdlib::error_call_method(receiver, name, args),
        HeapObject::Promise(_) => match PROMISE_HOOKS.get().and_then(|hooks| hooks.call_method) {
            Some(hook) => hook(receiver, name, args),
            None => trap(&format!("method not found: {name}")),
        },
        HeapObject::Generator(_) => {
            match GENERATOR_HOOKS.get().and_then(|hooks| hooks.call_method) {
                Some(hook) => hook(receiver, name, args),
                None => trap(&format!("method not found: {name}")),
            }
        }
        HeapObject::AsyncGenerator(_) => {
            match GENERATOR_HOOKS.get().and_then(|hooks| hooks.call_method) {
                Some(hook) => hook(receiver, name, args),
                None => trap(&format!("method not found: {name}")),
            }
        }
        HeapObject::Timer(_) => match TIMER_HOOKS.get().and_then(|hooks| hooks.call_method) {
            Some(hook) => hook(receiver, name, args),
            None => trap(&format!("method not found: {name}")),
        },
        HeapObject::AbortController(_) => match name {
            "abort" | "dispose" => {
                super::async_rt::abort_controller_abort(
                    receiver,
                    args.first().copied().unwrap_or_else(VmValue::undefined),
                );
                VmValue::undefined()
            }
            _ => trap(&format!("AbortController method not found: {name}")),
        },
        HeapObject::AbortSignal(_) => match ABORT_SIGNAL_HOOK.get() {
            Some(hook) => hook(receiver, name, args),
            None => trap(&format!("AbortSignal method not found: {name}")),
        },
        HeapObject::AbortListener(_) if name == "dispose" => {
            super::async_rt::abort_listener_dispose(receiver);
            VmValue::undefined()
        }
        _ if receiver.is_int() || receiver.is_float() || receiver.is_bool() => {
            super::stdlib::primitive_call_method(receiver, name, args)
        }
        HeapObject::Array(_)
        | HeapObject::Tuple(_)
        | HeapObject::Map(_)
        | HeapObject::Set(_)
        | HeapObject::Iterator(_) => {
            if name == "toString" {
                super::primitive::to_string(receiver)
            } else if name == "equals" && args.len() == 1 {
                VmValue::bool(super::primitive::eq(receiver, args[0]))
            } else {
                super::collections::call_collection_method(receiver, name, args)
            }
        }
        _ if name == "toString" => super::primitive::to_string(receiver),
        _ if name == "equals" && args.len() == 1 => {
            VmValue::bool(super::primitive::eq(receiver, args[0]))
        }
        _ => trap(&format!("method not found: {name}")),
    }
}

pub fn call_super_method(
    receiver: VmValue,
    base: &VmClassMeta,
    name: &str,
    args: &[VmValue],
) -> VmValue {
    let base_id = register_class_meta(base);
    let is_static = matches!(object_snapshot(receiver), Some(HeapObject::Class(_)));
    let method = find_method(base_id, name, args.len(), is_static)
        .unwrap_or_else(|| trap(&format!("super method not found: {name}")));
    invoke_fn(method.fn_index, receiver, args)
}

pub fn has_instance_method(value: VmValue, name: &str) -> bool {
    match object_snapshot(value) {
        Some(HeapObject::Object(object)) => has_method(object.meta_id, name, false),
        _ => false,
    }
}

mod dispatch;
mod meta;
mod rtti;

pub(crate) use dispatch::*;
pub(crate) use meta::*;
pub(crate) use rtti::*;
