use super::*;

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
        HeapObject::RegExp(_) => match REGEXP_HOOKS.get().and_then(|hooks| hooks.member_set) {
            Some(hook) => hook(value, name, new_value),
            None => trap("member is not writable"),
        },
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
    if crate::vm::primitive::is_obj_kind(value, VmObjKind::String) {
        return crate::vm::primitive::str_index(value, index);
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
