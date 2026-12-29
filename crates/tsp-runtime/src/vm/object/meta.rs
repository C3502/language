#![allow(unused_imports)]

use super::*;

use std::collections::BTreeSet;

use crate::vm::abi::{
    self, VmClassMeta, VmEnumMeta, VmFn, VmObjKind, VmTypeDesc, VmTypeKind, VmValue,
};
use crate::vm::error::trap;
use crate::vm::heap::{
    HeapObject, RootGuard, VmArray, VmBoundMethod, VmBox, VmClass, VmClosure, VmEnum, VmField,
    VmMethodGroup, VmObject,
};
use crate::vm::{
    alloc_object, with_heap, with_runtime, ClassMeta, EnumMetaInfo, FieldMeta, MethodMeta,
    VmBuiltinFn,
};

pub(crate) fn class_meta(meta_id: u32) -> Option<ClassMeta> {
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

pub(crate) fn find_own_static_field(meta_id: u32, name: &str) -> Option<u32> {
    class_meta(meta_id)?
        .static_fields
        .into_iter()
        .find(|field| field.name == name)
        .map(|field| field.index)
}

pub(crate) fn find_static_field(meta_id: u32, name: &str) -> Option<(u32, u32)> {
    meta_chain(meta_id).into_iter().find_map(|meta| {
        meta.static_fields
            .into_iter()
            .find(|field| field.name == name)
            .map(|field| (meta.type_id, field.index))
    })
}

pub(crate) fn static_value(meta_id: u32, index: u32) -> VmValue {
    class_meta(meta_id)
        .and_then(|meta| meta.static_values.get(index as usize).copied())
        .unwrap_or_else(VmValue::undefined)
}

pub(crate) fn update_static_value(meta_id: u32, index: u32, value: VmValue) {
    with_runtime(|runtime| {
        if let Some(meta) = runtime.classes.get_mut(&meta_id) {
            if let Some(slot) = meta.static_values.get_mut(index as usize) {
                *slot = value;
            }
        }
    });
}

pub(crate) fn find_object_field(object: &VmObject, name: &str) -> Option<usize> {
    object.fields.iter().position(|field| field.name == name)
}

pub(crate) fn find_class_field(class_value: &VmClass, name: &str) -> Option<usize> {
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

pub(crate) fn method_receiver(
    receiver: VmValue,
    name: &str,
    start_meta_id: u32,
    args: &[VmValue],
) -> VmValue {
    let method = find_method(start_meta_id, name, args.len(), false)
        .unwrap_or_else(|| trap(&format!("method not found: {name}")));
    invoke_fn(method.fn_index, receiver, args)
}

pub(crate) fn static_method_receiver(
    receiver: VmValue,
    name: &str,
    start_meta_id: u32,
    args: &[VmValue],
) -> VmValue {
    let method = find_method(start_meta_id, name, args.len(), true)
        .unwrap_or_else(|| trap(&format!("static method not found: {name}")));
    invoke_fn(method.fn_index, receiver, args)
}

pub(crate) fn accessor(
    start_meta_id: u32,
    prefix: &str,
    name: &str,
    argc: usize,
    is_static: bool,
) -> Option<MethodMeta> {
    find_method(start_meta_id, &format!("{prefix}{name}"), argc, is_static)
}

pub(crate) fn register_function(function: VmFn) -> u32 {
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
