use super::*;

pub fn iterator_new(source: VmValue, mode: u8) -> VmValue {
    let _root = RootGuard::new(source);
    alloc_object(HeapObject::Iterator(VmIterator {
        source,
        index: 0,
        mode,
        aux: VmValue::undefined(),
        done: false,
        custom: 0,
    }))
}

pub(crate) fn match_all_iterator(source: VmValue, regexp: VmValue) -> VmValue {
    let _roots = RootGuard::new_many(&[source, regexp]);
    alloc_object(HeapObject::Iterator(VmIterator {
        source,
        index: 0,
        mode: ITERATOR_MODE_VALUES,
        aux: regexp,
        done: false,
        custom: ITERATOR_MODE_MATCH_ALL,
    }))
}

pub(super) fn iterator_item(source: VmValue, index: &mut u32, mode: u8) -> Option<VmValue> {
    if primitive::is_obj_kind(source, VmObjKind::Array)
        || primitive::is_obj_kind(source, VmObjKind::Tuple)
    {
        let items = array::items_snapshot(source);
        let position = *index as usize;
        let value = items.get(position).copied()?;
        *index = index.saturating_add(1);
        return Some(match mode {
            ITERATOR_MODE_KEYS => VmValue::int(position as i64),
            ITERATOR_MODE_ENTRIES => array::array_new(&[VmValue::int(position as i64), value]),
            _ => value,
        });
    }
    if primitive::is_obj_kind(source, VmObjKind::String) {
        let bytes = primitive::as_string_bytes(source)?;
        let units = crate::core::wtf8::to_utf16(&crate::core::wtf8::decode(&bytes));
        let mut cursor = *index as usize;
        if cursor >= units.len() {
            return None;
        }
        let first = units[cursor];
        cursor += 1;
        if (0xD800..=0xDBFF).contains(&first)
            && units
                .get(cursor)
                .is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit))
        {
            cursor += 1;
        }
        let result = primitive::str_from_utf16_units(&units[*index as usize..cursor]);
        *index = u32::try_from(cursor).unwrap_or_else(|_| trap("string iterator offset overflow"));
        return Some(result);
    }
    if primitive::is_obj_kind(source, VmObjKind::Map) {
        let (entries, _) = map_entries(source);
        let mut position = *index as usize;
        while position < entries.len() && !entries[position].alive {
            position += 1;
        }
        let entry = entries.get(position)?;
        *index = u32::try_from(position + 1).unwrap_or_else(|_| trap("iterator index overflow"));
        return Some(match mode {
            ITERATOR_MODE_KEYS => entry.key,
            ITERATOR_MODE_VALUES => entry.value,
            _ => array::array_new(&[entry.key, entry.value]),
        });
    }
    if primitive::is_obj_kind(source, VmObjKind::Set) {
        let (entries, _) = set_entries(source);
        let mut position = *index as usize;
        while position < entries.len() && !entries[position].alive {
            position += 1;
        }
        let entry = entries.get(position)?;
        *index = u32::try_from(position + 1).unwrap_or_else(|_| trap("iterator index overflow"));
        return Some(if mode == ITERATOR_MODE_ENTRIES {
            array::array_new(&[entry.value, entry.value])
        } else {
            entry.value
        });
    }
    None
}

pub fn iterator_next(iterator: VmValue) -> VmValue {
    let id = iterator
        .as_obj()
        .unwrap_or_else(|| trap("expected an iterator"));
    let snapshot = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Iterator(value)) => value.clone(),
        _ => trap("expected an iterator"),
    });
    if snapshot.done {
        return iterator_result(false, VmValue::undefined());
    }
    if snapshot.custom == ITERATOR_MODE_MATCH_ALL {
        let result = crate::vm::object::regexp_match_all_next(snapshot.source, snapshot.aux);
        if error_pending() {
            return VmValue::undefined();
        }
        if result.is_undefined() {
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Iterator(iterator) = object {
                        iterator.done = true;
                    }
                });
            });
            return iterator_result(false, VmValue::undefined());
        }
        return iterator_result(true, result);
    }
    let mut cursor = snapshot.index;
    if let Some(value) = iterator_item(snapshot.source, &mut cursor, snapshot.mode) {
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Iterator(iterator) = object {
                    iterator.index = cursor;
                }
            });
        });
        return iterator_result(true, value);
    }
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Iterator(iterator) = object {
                iterator.done = true;
                iterator.index = cursor;
            }
        });
    });
    iterator_result(false, VmValue::undefined())
}

pub fn iterable_to_array(value: VmValue) -> VmValue {
    if primitive::is_obj_kind(value, VmObjKind::Array)
        || primitive::is_obj_kind(value, VmObjKind::Tuple)
    {
        return array::array_new(&array::items_snapshot(value));
    }
    if primitive::is_obj_kind(value, VmObjKind::String) {
        let result = array::array_new(&[]);
        let iterator = iterator_new(value, ITERATOR_MODE_VALUES);
        let _roots = RootGuard::new_many(&[value, result, iterator]);
        loop {
            let step = if primitive::is_obj_kind(iterator, VmObjKind::Generator) {
                crate::vm::async_rt::generator_next(iterator)
            } else {
                iterator_next(iterator)
            };
            if error_pending() {
                return VmValue::undefined();
            }
            let (done, item) = iterator_step(step);
            if done {
                break;
            }
            array::array_push(result, &[item]);
        }
        return result;
    }
    if primitive::is_obj_kind(value, VmObjKind::Map)
        || primitive::is_obj_kind(value, VmObjKind::Set)
        || primitive::is_obj_kind(value, VmObjKind::Iterator)
        || primitive::is_obj_kind(value, VmObjKind::Generator)
    {
        let mode = if primitive::is_obj_kind(value, VmObjKind::Map) {
            ITERATOR_MODE_ENTRIES
        } else {
            ITERATOR_MODE_VALUES
        };
        let iterator = if primitive::is_obj_kind(value, VmObjKind::Iterator)
            || primitive::is_obj_kind(value, VmObjKind::Generator)
        {
            value
        } else {
            iterator_new(value, mode)
        };
        let result = array::array_new(&[]);
        let _roots = RootGuard::new_many(&[value, iterator, result]);
        loop {
            let step = if primitive::is_obj_kind(iterator, VmObjKind::Generator) {
                crate::vm::async_rt::generator_next(iterator)
            } else {
                iterator_next(iterator)
            };
            if error_pending() {
                return VmValue::undefined();
            }
            let (done, item) = iterator_step(step);
            if done {
                break;
            }
            array::array_push(result, &[item]);
        }
        return result;
    }
    let iterator_method = object::member_get(value, "iterator");
    if iterator_method.is_undefined() {
        trap("value is not iterable");
    }
    let iterator = object::call_value(iterator_method, &[]);
    if error_pending() {
        return VmValue::undefined();
    }
    let result = array::array_new(&[]);
    let _roots = RootGuard::new_many(&[value, iterator, result]);
    loop {
        let step = object::call_method(iterator, "next", &[]);
        if error_pending() {
            return VmValue::undefined();
        }
        let (done, item) = iterator_step(step);
        if done {
            break;
        }
        array::array_push(result, &[item]);
    }
    result
}

pub(super) fn iterator_step(step: VmValue) -> (bool, VmValue) {
    if let Some(HeapObject::Enum(enumeration)) = object::object_snapshot(step) {
        let done = enumeration.variant == 1;
        let item = enumeration
            .payload
            .first()
            .copied()
            .unwrap_or_else(VmValue::undefined);
        return (done, item);
    }
    let done_value = object::member_get(step, "done");
    let done = if let Some(value) = done_value.as_bool() {
        value
    } else if let Some(value) = done_value.as_int() {
        value != 0
    } else {
        !done_value.is_nullish()
    };
    (done, object::member_get(step, "value"))
}

pub fn for_in_keys(value: VmValue) -> VmValue {
    if primitive::is_obj_kind(value, VmObjKind::Array)
        || primitive::is_obj_kind(value, VmObjKind::Tuple)
    {
        let values = (0..array::length(value))
            .map(|index| primitive::str_from_str(&index.to_string()))
            .collect::<Vec<_>>();
        return array::array_new(&values);
    }
    if primitive::is_obj_kind(value, VmObjKind::String) {
        let length = primitive::str_utf16_len(value);
        if length > u32::MAX as usize {
            trap("string index range overflow");
        }
        let values = (0..length)
            .map(|index| primitive::str_from_str(&index.to_string()))
            .collect::<Vec<_>>();
        return array::array_new(&values);
    }
    if primitive::is_obj_kind(value, VmObjKind::Object) {
        let fields = object::object_field_names(value);
        let values = fields
            .iter()
            .map(|field| primitive::str_from_str(field))
            .collect::<Vec<_>>();
        return array::array_new(&values);
    }
    array::array_new(&[])
}
