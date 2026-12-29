//! Object, class, method, closure, enum, indexing, and type dispatch.

use std::collections::BTreeSet;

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

fn class_meta(meta_id: u32) -> Option<ClassMeta> {
    with_runtime(|runtime| runtime.classes.get(&meta_id).cloned())
}

pub(crate) fn meta_chain(start: u32) -> Vec<ClassMeta> {
    let mut result = Vec::new();
    let mut current = start;
    let mut visited = BTreeSet::new();
    while current != 0 && visited.insert(current) {
        let Some(meta) = class_meta(current) else {
            break;
        };
        current = meta.parent_type_id;
        result.push(meta);
    }
    result
}

pub(crate) fn find_method(
    start: u32,
    name: &str,
    argc: usize,
    is_static: bool,
) -> Option<MethodMeta> {
    meta_chain(start).into_iter().find_map(|meta| {
        let entries = if is_static {
            meta.static_methods
        } else {
            meta.methods
        };
        entries.into_iter().find(|entry| {
            entry.name == name && argc >= entry.min_args as usize && argc <= entry.max_args as usize
        })
    })
}

pub(crate) fn has_method(start: u32, name: &str, is_static: bool) -> bool {
    meta_chain(start).into_iter().any(|meta| {
        let entries = if is_static {
            meta.static_methods
        } else {
            meta.methods
        };
        entries.iter().any(|entry| entry.name == name)
    })
}

fn find_own_static_field(meta_id: u32, name: &str) -> Option<u32> {
    class_meta(meta_id)?
        .static_fields
        .into_iter()
        .find(|field| field.name == name)
        .map(|field| field.index)
}

fn find_static_field(meta_id: u32, name: &str) -> Option<(u32, u32)> {
    meta_chain(meta_id).into_iter().find_map(|meta| {
        meta.static_fields
            .into_iter()
            .find(|field| field.name == name)
            .map(|field| (meta.type_id, field.index))
    })
}

fn static_value(meta_id: u32, index: u32) -> VmValue {
    class_meta(meta_id)
        .and_then(|meta| meta.static_values.get(index as usize).copied())
        .unwrap_or_else(VmValue::undefined)
}

fn update_static_value(meta_id: u32, index: u32, value: VmValue) {
    with_runtime(|runtime| {
        if let Some(meta) = runtime.classes.get_mut(&meta_id) {
            if let Some(slot) = meta.static_values.get_mut(index as usize) {
                *slot = value;
            }
        }
    });
}

fn find_object_field(object: &VmObject, name: &str) -> Option<usize> {
    object.fields.iter().position(|field| field.name == name)
}

fn find_class_field(class_value: &VmClass, name: &str) -> Option<usize> {
    class_value
        .fields
        .iter()
        .position(|field| field.name == name)
}

pub(crate) fn object_snapshot(value: VmValue) -> Option<HeapObject> {
    let id = value.as_obj()?;
    with_heap(|heap| heap.object(id).cloned())
}

pub(crate) fn object_field_names(value: VmValue) -> Vec<String> {
    match object_snapshot(value) {
        Some(HeapObject::Object(object)) => {
            object.fields.into_iter().map(|field| field.name).collect()
        }
        _ => Vec::new(),
    }
}

pub(crate) fn invoke_fn(fn_index: u32, self_val: VmValue, args: &[VmValue]) -> VmValue {
    let function = with_runtime(|runtime| runtime.function(fn_index))
        .unwrap_or_else(|| trap("invalid VM function handle"));
    let mut rooted = Vec::with_capacity(args.len() + 1);
    rooted.push(self_val);
    rooted.extend_from_slice(args);
    let _roots = RootGuard::new_many(&rooted);
    abi::boundary::invoke_vm_fn(function, self_val, VmValue::undefined(), args)
}

pub(crate) fn invoke_fn_with_closure(
    fn_index: u32,
    self_val: VmValue,
    closure: VmValue,
    args: &[VmValue],
) -> VmValue {
    let function = with_runtime(|runtime| runtime.function(fn_index))
        .unwrap_or_else(|| trap("invalid VM function handle"));
    let mut rooted = Vec::with_capacity(args.len() + 2);
    rooted.push(self_val);
    rooted.push(closure);
    rooted.extend_from_slice(args);
    let _roots = RootGuard::new_many(&rooted);
    abi::boundary::invoke_vm_fn(function, self_val, closure, args)
}

fn method_receiver(receiver: VmValue, name: &str, start_meta_id: u32, args: &[VmValue]) -> VmValue {
    let method = find_method(start_meta_id, name, args.len(), false)
        .unwrap_or_else(|| trap(&format!("method not found: {name}")));
    invoke_fn(method.fn_index, receiver, args)
}

fn static_method_receiver(
    receiver: VmValue,
    name: &str,
    start_meta_id: u32,
    args: &[VmValue],
) -> VmValue {
    let method = find_method(start_meta_id, name, args.len(), true)
        .unwrap_or_else(|| trap(&format!("static method not found: {name}")));
    invoke_fn(method.fn_index, receiver, args)
}

fn accessor(
    start_meta_id: u32,
    prefix: &str,
    name: &str,
    argc: usize,
    is_static: bool,
) -> Option<MethodMeta> {
    find_method(start_meta_id, &format!("{prefix}{name}"), argc, is_static)
}

fn register_function(function: VmFn) -> u32 {
    with_runtime(|runtime| runtime.register_function(function))
}

/// Register or refresh a class metadata record, copying all C strings and
/// tables into owned Rust data.
pub fn register_class_meta(meta: &VmClassMeta) -> u32 {
    let methods = abi::boundary::read_method_entries(meta.methods, meta.method_count);
    let static_methods =
        abi::boundary::read_method_entries(meta.static_methods, meta.static_method_count);
    let static_fields =
        abi::boundary::read_field_entries(meta.static_fields, meta.static_field_count);
    let fields = abi::boundary::read_field_entries(meta.fields, meta.field_count);
    let interfaces = abi::boundary::read_u32s(meta.interfaces, meta.interface_count);
    let static_values =
        abi::boundary::read_vm_values(meta.static_values.cast_const(), meta.static_field_count);
    let method_names = methods
        .iter()
        .map(|entry| {
            (
                abi::boundary::c_str_to_string(entry.name),
                entry.fn_,
                entry.min_args,
                entry.max_args,
            )
        })
        .collect::<Vec<_>>();
    let static_method_names = static_methods
        .iter()
        .map(|entry| {
            (
                abi::boundary::c_str_to_string(entry.name),
                entry.fn_,
                entry.min_args,
                entry.max_args,
            )
        })
        .collect::<Vec<_>>();
    let static_field_names = static_fields
        .iter()
        .map(|entry| (abi::boundary::c_str_to_string(entry.name), entry.index))
        .collect::<Vec<_>>();
    let field_names = fields
        .iter()
        .map(|entry| (abi::boundary::c_str_to_string(entry.name), entry.index))
        .collect::<Vec<_>>();

    with_runtime(|runtime| {
        let methods = method_names
            .into_iter()
            .map(|(name, function, min_args, max_args)| MethodMeta {
                name,
                fn_index: runtime.register_function(function),
                min_args,
                max_args,
            })
            .collect();
        let static_methods = static_method_names
            .into_iter()
            .map(|(name, function, min_args, max_args)| MethodMeta {
                name,
                fn_index: runtime.register_function(function),
                min_args,
                max_args,
            })
            .collect();
        let static_fields = static_field_names
            .into_iter()
            .map(|(name, index)| FieldMeta { name, index })
            .collect::<Vec<_>>();
        let fields = field_names
            .into_iter()
            .map(|(name, index)| FieldMeta { name, index })
            .collect::<Vec<_>>();
        let required_static_values = static_fields
            .iter()
            .map(|field| field.index as usize + 1)
            .max()
            .unwrap_or(0)
            .max(static_values.len());
        let mut values = vec![VmValue::undefined(); required_static_values];
        values[..static_values.len()].copy_from_slice(&static_values);
        if let Some(previous) = runtime.classes.get(&meta.type_id) {
            if previous.static_values.len() == values.len() {
                values = previous.static_values.clone();
            }
        }
        runtime.classes.insert(
            meta.type_id,
            ClassMeta {
                name: abi::boundary::c_str_to_string(meta.name),
                type_id: meta.type_id,
                parent_type_id: meta.parent_type_id,
                interfaces,
                methods,
                static_methods,
                static_fields,
                static_values: values,
                fields,
            },
        );
        meta.type_id
    })
}

pub fn register_enum_meta(meta: &VmEnumMeta) -> u32 {
    let info = EnumMetaInfo {
        name: abi::boundary::c_str_to_string(meta.name),
        type_id: meta.type_id,
        variants: abi::boundary::read_c_str_array(meta.variant_names, meta.variant_count),
    };
    with_runtime(|runtime| {
        runtime.enums.insert(meta.type_id, info);
        meta.type_id
    })
}

/// Register enum metadata without requiring a raw C metadata table.  Standard
/// library values are created by the safe VM itself and therefore keep owned
/// names/variant strings.
pub(crate) fn register_enum_meta_owned(name: &str, type_id: u32, variants: &[&str]) -> u32 {
    with_runtime(|runtime| {
        runtime.enums.insert(
            type_id,
            EnumMetaInfo {
                name: name.to_owned(),
                type_id,
                variants: variants
                    .iter()
                    .map(|variant| (*variant).to_owned())
                    .collect(),
            },
        );
        type_id
    })
}

pub(crate) fn enum_new_owned(
    name: &str,
    type_id: u32,
    variants: &[&str],
    variant: u32,
    payload: &[VmValue],
) -> VmValue {
    register_enum_meta_owned(name, type_id, variants);
    if variant >= variants.len() as u32 {
        trap("invalid enum variant");
    }
    let _roots = RootGuard::new_many(payload);
    alloc_object(HeapObject::Enum(VmEnum {
        meta_id: type_id,
        variant,
        payload: payload.to_vec(),
    }))
}

pub fn class_new(meta: &VmClassMeta) -> VmValue {
    let meta_id = register_class_meta(meta);
    alloc_object(HeapObject::Class(VmClass {
        meta_id,
        fields: Vec::new(),
    }))
}

pub fn obj_new(meta: &VmClassMeta) -> VmValue {
    let meta_id = register_class_meta(meta);
    alloc_object(HeapObject::Object(VmObject {
        meta_id,
        fields: Vec::new(),
        bound_cache: Vec::new(),
    }))
}

pub(crate) fn plain_object() -> VmValue {
    alloc_object(HeapObject::Object(VmObject {
        meta_id: 0,
        fields: Vec::new(),
        bound_cache: Vec::new(),
    }))
}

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
        HeapObject::Date(_) => super::stdlib::date_member_get(value, name),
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
        HeapObject::Generator(_) => super::async_rt::generator_member_get(value, name),
        HeapObject::Promise(_) => super::async_rt::promise_member_get(value, name),
        HeapObject::AbortController(controller) if name == "signal" => {
            VmValue::obj(controller.signal)
        }
        HeapObject::AbortSignal(signal) => match name {
            "aborted" => VmValue::bool(signal.aborted),
            "reason" => signal.reason,
            _ => bound_method(value, name),
        },
        HeapObject::Timer(timer) if name == "active" => VmValue::bool(timer.active),
        HeapObject::Timer(_) => super::async_rt::timer_member_get(value, name),
        HeapObject::RegExp(_) => super::regexp::regexp_member_get(value, name),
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

pub fn member_set(value: VmValue, name: &str, new_value: VmValue) {
    if value.is_nullish() {
        trap("cannot set a member of null or undefined");
    }
    let Some(object) = object_snapshot(value) else {
        trap("member is not writable");
    };
    match object {
        HeapObject::Object(object) => {
            let id = value.as_obj().expect("object handle");
            if let Some(index) = find_object_field(&object, name) {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Object(object) = object {
                            object.fields[index].value = new_value;
                        }
                    })
                });
                return;
            }
            if let Some(setter) = accessor(object.meta_id, "set_", name, 1, false) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            let _ = with_heap(|heap| {
                heap.with_object_mut(id, |object| {
                    if let HeapObject::Object(object) = object {
                        object.fields.push(VmField {
                            name: name.to_owned(),
                            value: new_value,
                        });
                    }
                })
            });
        }
        HeapObject::Class(class_value) => {
            let id = value.as_obj().expect("class handle");
            if let Some(index) = find_class_field(&class_value, name) {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Class(class_value) = object {
                            class_value.fields[index].value = new_value;
                        }
                    })
                });
                return;
            }
            if let Some(index) = find_own_static_field(class_value.meta_id, name) {
                update_static_value(class_value.meta_id, index, new_value);
                return;
            }
            if class_meta(class_value.meta_id)
                .is_some_and(|meta| meta.static_methods.iter().any(|method| method.name == name))
            {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Class(class_value) = object {
                            set_dynamic_field(&mut class_value.fields, name, new_value);
                        }
                    })
                });
                return;
            }
            if let Some(setter) = accessor(class_value.meta_id, "set_", name, 1, true) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            if find_static_field(class_value.meta_id, name).is_some()
                || accessor(class_value.meta_id, "get_", name, 0, true).is_some()
                || has_method(class_value.meta_id, name, true)
            {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Class(class_value) = object {
                            set_dynamic_field(&mut class_value.fields, name, new_value);
                        }
                    })
                });
                return;
            }
            trap("unknown static field");
        }
        HeapObject::Error(_) => {
            let id = value.as_obj().expect("error handle");
            let writable = matches!(name, "name" | "message" | "cause" | "stack" | "errors");
            if writable {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Error(error) = object {
                            match name {
                                "name" => error.name = new_value,
                                "message" => error.message = new_value,
                                "cause" => error.cause = new_value,
                                "stack" => error.stack = new_value,
                                "errors" => error.errors = new_value,
                                _ => {}
                            }
                        }
                    })
                });
                return;
            }
            trap("member is not writable");
        }
        HeapObject::RegExp(_) => super::regexp::regexp_member_set(value, name, new_value),
        _ => trap("member is not writable"),
    }
}

fn set_dynamic_field(fields: &mut Vec<VmField>, name: &str, value: VmValue) {
    if let Some(field) = fields.iter_mut().find(|field| field.name == name) {
        field.value = value;
    } else {
        fields.push(VmField {
            name: name.to_owned(),
            value,
        });
    }
}

pub fn member_get_super(value: VmValue, base: &VmClassMeta, name: &str) -> VmValue {
    let base_id = register_class_meta(base);
    member_get_super_id(value, base_id, name)
}

fn member_get_super_id(value: VmValue, base_id: u32, name: &str) -> VmValue {
    let Some(object) = object_snapshot(value) else {
        return VmValue::undefined();
    };
    match object {
        HeapObject::Object(_) => {
            if let Some(getter) = accessor(base_id, "get_", name, 0, false) {
                return invoke_fn(getter.fn_index, value, &[]);
            }
            if has_method(base_id, name, false) {
                return bind_method_id(value, Some(name), base_id, None, false);
            }
            member_get(value, name)
        }
        HeapObject::Class(_) => {
            if let Some(getter) = accessor(base_id, "get_", name, 0, true) {
                return invoke_fn(getter.fn_index, value, &[]);
            }
            if has_method(base_id, name, true) {
                return bind_method_id(value, Some(name), base_id, None, true);
            }
            member_get(value, name)
        }
        _ => VmValue::undefined(),
    }
}

pub fn member_set_super(value: VmValue, base: &VmClassMeta, name: &str, new_value: VmValue) {
    let base_id = register_class_meta(base);
    let Some(object) = object_snapshot(value) else {
        trap("member is not writable");
    };
    match object {
        HeapObject::Object(object) => {
            if let Some(setter) = accessor(base_id, "set_", name, 1, false) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            if let Some(index) = find_object_field(&object, name) {
                let id = value.as_obj().expect("object handle");
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Object(object) = object {
                            object.fields[index].value = new_value;
                        }
                    })
                });
                return;
            }
            if let Some(setter) = accessor(object.meta_id, "set_", name, 1, false) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            member_set(value, name, new_value);
        }
        HeapObject::Class(class_value) => {
            if let Some(setter) = accessor(base_id, "set_", name, 1, true) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            if let Some(index) = find_own_static_field(class_value.meta_id, name) {
                update_static_value(class_value.meta_id, index, new_value);
                return;
            }
            let id = value.as_obj().expect("class handle");
            if let Some(index) = find_class_field(&class_value, name) {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Class(class_value) = object {
                            class_value.fields[index].value = new_value;
                        }
                    })
                });
                return;
            }
            if class_meta(class_value.meta_id)
                .is_some_and(|meta| meta.static_methods.iter().any(|method| method.name == name))
            {
                let _ = with_heap(|heap| {
                    heap.with_object_mut(id, |object| {
                        if let HeapObject::Class(class_value) = object {
                            set_dynamic_field(&mut class_value.fields, name, new_value);
                        }
                    })
                });
                return;
            }
            if let Some(setter) = accessor(class_value.meta_id, "set_", name, 1, true) {
                invoke_fn(setter.fn_index, value, &[new_value]);
                return;
            }
            let _ = with_heap(|heap| {
                heap.with_object_mut(id, |object| {
                    if let HeapObject::Class(class_value) = object {
                        set_dynamic_field(&mut class_value.fields, name, new_value);
                    }
                })
            });
        }
        _ => trap("member is not writable"),
    }
}

pub fn index_get(value: VmValue, index: VmValue) -> VmValue {
    if super::primitive::is_obj_kind(value, VmObjKind::String) {
        return super::primitive::str_index(value, index);
    }
    match object_snapshot(value) {
        Some(HeapObject::Array(array)) => {
            let index = index.as_int();
            if index.is_none_or(|index| index < 0 || index as usize >= array.items.len()) {
                trap("array index out of bounds");
            }
            array.items[index.unwrap() as usize]
        }
        Some(HeapObject::Tuple(tuple)) => {
            let index = index.as_int();
            if index.is_none_or(|index| index < 0 || index as usize >= tuple.items.len()) {
                trap("tuple index out of bounds");
            }
            tuple.items[index.unwrap() as usize]
        }
        _ => trap("value is not indexable"),
    }
}

pub fn index_set(value: VmValue, index: VmValue, new_value: VmValue) {
    let Some(object) = object_snapshot(value) else {
        trap("value is not index-writable");
    };
    let index = index.as_int();
    match object {
        HeapObject::Array(array) => {
            if index.is_none_or(|index| index < 0 || index as usize >= array.items.len()) {
                trap("array index out of bounds");
            }
            let id = value.as_obj().expect("array handle");
            let index = index.unwrap() as usize;
            let _ = with_heap(|heap| {
                heap.with_object_mut(id, |object| {
                    if let HeapObject::Array(array) = object {
                        array.items[index] = new_value;
                    }
                })
            });
        }
        HeapObject::Tuple(tuple) => {
            if tuple.is_readonly {
                trap("cannot assign to a readonly tuple");
            }
            if index.is_none_or(|index| index < 0 || index as usize >= tuple.items.len()) {
                trap("tuple index out of bounds");
            }
            let id = value.as_obj().expect("tuple handle");
            let index = index.unwrap() as usize;
            let _ = with_heap(|heap| {
                heap.with_object_mut(id, |object| {
                    if let HeapObject::Tuple(tuple) = object {
                        tuple.items[index] = new_value;
                    }
                })
            });
        }
        _ => trap("value is not index-writable"),
    }
}

pub fn call_value(callee: VmValue, args: &[VmValue]) -> VmValue {
    let Some(object) = object_snapshot(callee) else {
        trap("value is not callable");
    };
    match object {
        HeapObject::Closure(closure) => {
            invoke_fn_with_closure(closure.fn_index, VmValue::undefined(), callee, args)
        }
        HeapObject::BoundMethod(bound) => {
            if bound.start_meta_id != 0 {
                if bound.is_static {
                    static_method_receiver(bound.receiver, &bound.name, bound.start_meta_id, args)
                } else {
                    method_receiver(bound.receiver, &bound.name, bound.start_meta_id, args)
                }
            } else {
                call_method(bound.receiver, &bound.name, args)
            }
        }
        HeapObject::MethodGroup(group) => {
            if args.len() != 1
                || !args[0].is_int()
                || args[0].as_int().is_some_and(|index| index < 0)
            {
                trap("invalid overload projection");
            }
            let index = args[0].as_int().unwrap_or_default() as usize;
            let slot = group
                .slots
                .get(index)
                .unwrap_or_else(|| trap("invalid overload projection"));
            if group.start_meta_id == 0 {
                member_get(group.receiver, slot)
            } else {
                member_get_super_id(group.receiver, group.start_meta_id, slot)
            }
        }
        HeapObject::Builtin(builtin) => {
            let mut name = builtin.name;
            if let Some(member) = builtin.member {
                name.push('.');
                name.push_str(&member);
            }
            let mut rooted = Vec::with_capacity(args.len() + 1);
            rooted.push(callee);
            rooted.extend_from_slice(args);
            let _roots = RootGuard::new_many(&rooted);
            if let Some(function) = builtin.c_call {
                let cname = std::ffi::CString::new(name).unwrap_or_default();
                function(cname.as_ptr(), args.len() as u32, args.as_ptr())
            } else {
                let function = with_runtime(|runtime| runtime.builtin(builtin.fn_index))
                    .unwrap_or_else(|| trap("invalid VM builtin handle"));
                function(&name, args)
            }
        }
        HeapObject::Class(_) => {
            if find_method(
                object_snapshot(callee)
                    .and_then(|object| match object {
                        HeapObject::Class(class_value) => Some(class_value.meta_id),
                        _ => None,
                    })
                    .unwrap_or(0),
                "new",
                args.len(),
                true,
            )
            .is_some()
            {
                call_method(callee, "new", args)
            } else {
                trap("value is not callable");
            }
        }
        _ => trap("value is not callable"),
    }
}

pub fn call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    if receiver.is_nullish() {
        trap("cannot call a method on null or undefined");
    }
    if receiver.is_int() || receiver.is_float() || receiver.is_bool() {
        return super::stdlib::primitive_call_method(receiver, name, args);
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
            let method = find_method(object.meta_id, name, args.len(), false)
                .unwrap_or_else(|| trap(&format!("method not found: {name}")));
            invoke_fn(method.fn_index, receiver, args)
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
                super::regexp::regexp_call_method(receiver, name, args)
            }
        }
        HeapObject::Date(_) => super::stdlib::date_call_method(receiver, name, args),
        HeapObject::String(_) => super::stdlib::string_call_method(receiver, name, args),
        HeapObject::Error(_) => super::stdlib::error_call_method(receiver, name, args),
        HeapObject::Promise(_) => super::async_rt::promise_call_method(receiver, name, args),
        HeapObject::Generator(_) => super::async_rt::generator_call_method(receiver, name, args),
        HeapObject::Timer(_) => super::async_rt::timer_call_method(receiver, name, args),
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
        HeapObject::AbortSignal(_) => {
            super::async_rt::abort_signal_call_method(receiver, name, args)
        }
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

fn class_implements(meta_id: u32, interface_id: u32) -> bool {
    meta_chain(meta_id)
        .into_iter()
        .any(|meta| meta.interfaces.contains(&interface_id))
}

fn desc_is_error_class(desc: &VmTypeDesc) -> bool {
    let name = abi::boundary::c_str_to_string(desc.name);
    if name == "Error" {
        return true;
    }
    desc.type_id != 0
        && meta_chain(desc.type_id)
            .into_iter()
            .any(|meta| meta.name == "Error")
}

fn instanceof_inner(value: VmValue, desc: &VmTypeDesc) -> bool {
    match desc.kind {
        VmTypeKind::Unknown => true,
        VmTypeKind::Int => value.is_int(),
        VmTypeKind::Float => value.is_float(),
        VmTypeKind::String => super::primitive::is_obj_kind(value, VmObjKind::String),
        VmTypeKind::Bool => value.is_bool(),
        VmTypeKind::Null => value.is_null(),
        VmTypeKind::Undefined => value.is_undefined(),
        VmTypeKind::Class => match object_snapshot(value) {
            Some(HeapObject::Error(_)) => desc_is_error_class(desc),
            Some(HeapObject::Object(object)) => meta_chain(object.meta_id)
                .into_iter()
                .any(|meta| meta.type_id == desc.type_id),
            _ => false,
        },
        VmTypeKind::Interface => match object_snapshot(value) {
            Some(HeapObject::Object(object)) => class_implements(object.meta_id, desc.type_id),
            _ => false,
        },
        VmTypeKind::Enum => matches!(
            object_snapshot(value),
            Some(HeapObject::Enum(enumeration)) if enumeration.meta_id == desc.type_id
        ),
        VmTypeKind::Union => abi::boundary::read_type_members(desc)
            .iter()
            .any(|member| instanceof_inner(value, member)),
        VmTypeKind::Intersection => abi::boundary::read_type_members(desc)
            .iter()
            .all(|member| instanceof_inner(value, member)),
    }
}

pub fn instanceof(value: VmValue, desc: &VmTypeDesc) -> bool {
    instanceof_inner(value, desc)
}

pub fn checked_cast(value: VmValue, desc: &VmTypeDesc) -> VmValue {
    if instanceof(value, desc) {
        value
    } else {
        let name = abi::boundary::c_str_to_string(desc.name);
        trap(&format!(
            "checked cast failed for {}",
            if name.is_empty() {
                "target type"
            } else {
                &name
            }
        ));
    }
}
