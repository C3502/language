use super::*;

pub(crate) fn class_implements(meta_id: u32, interface_id: u32) -> bool {
    meta_chain(meta_id)
        .into_iter()
        .any(|meta| meta.interfaces.contains(&interface_id))
}

pub(crate) fn desc_is_error_class(desc: &VmTypeDesc) -> bool {
    desc.type_id == crate::vm::stdlib::ERROR_TYPE_ID
        || abi::boundary::c_str_to_string(desc.name) == "Error"
}

/// Whether `meta_id` belongs to a class that extends the built-in `Error`.
pub(crate) fn meta_is_error(meta_id: u32) -> bool {
    meta_chain(meta_id)
        .into_iter()
        .any(|meta| meta.type_id == crate::vm::stdlib::ERROR_TYPE_ID)
}

pub(crate) fn instanceof_inner(value: VmValue, desc: &VmTypeDesc) -> bool {
    match desc.kind {
        VmTypeKind::Unknown => true,
        VmTypeKind::Int => value.is_int(),
        VmTypeKind::Float => value.is_float(),
        VmTypeKind::String => crate::vm::primitive::is_obj_kind(value, VmObjKind::String),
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
