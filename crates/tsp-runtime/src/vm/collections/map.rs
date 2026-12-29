use super::*;

pub(super) fn same_value_zero(left: VmValue, right: VmValue) -> bool {
    if left.is_float() && right.is_float() {
        let a = left.as_float().unwrap_or(f64::NAN);
        let b = right.as_float().unwrap_or(f64::NAN);
        if a.is_nan() && b.is_nan() {
            return true;
        }
    }
    primitive::eq(left, right)
}

pub(super) fn normalize_key(value: VmValue) -> VmValue {
    if value.is_float() && value.as_float().unwrap_or(0.0) == 0.0 {
        VmValue::float(0.0)
    } else {
        value
    }
}

pub(super) fn mix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

pub(super) fn is_hashable(value: VmValue) -> bool {
    primitive::is_obj_kind(value, VmObjKind::Object)
        && object::has_instance_method(value, "hashCode")
        && object::has_instance_method(value, "equals")
}

pub(super) fn key_hash(value: VmValue) -> Option<u64> {
    let _root = RootGuard::new(value);
    if primitive::is_obj_kind(value, VmObjKind::String) {
        return Some(mix64(primitive::string_hash_bytes(
            &primitive::as_string_bytes(value).unwrap_or_default(),
        )));
    }
    if is_hashable(value) {
        let code = object::call_method(value, "hashCode", &[]);
        if error_pending() {
            return None;
        }
        let code = code
            .as_int()
            .unwrap_or_else(|| trap("hashCode must return an Int"));
        return Some(mix64(code as u64));
    }
    match value.tag() {
        Some(crate::vm::VmValTag::Undefined) => Some(0x1111_1111_1111_1111),
        Some(crate::vm::VmValTag::Null) => Some(0x2222_2222_2222_2222),
        Some(crate::vm::VmValTag::Bool) => {
            Some(mix64(0x300 + u64::from(value.as_bool().unwrap_or(false))))
        }
        Some(crate::vm::VmValTag::Int) => Some(mix64(value.as_int().unwrap_or_default() as u64)),
        Some(crate::vm::VmValTag::Float) => {
            let bits = primitive::float_hash_bits(value.as_float().unwrap_or(f64::NAN));
            Some(mix64(bits ^ (bits >> 32)))
        }
        Some(crate::vm::VmValTag::Obj) => {
            Some(mix64(value.as_obj().map_or(0, |id| u64::from(id.raw()))))
        }
        None => Some(0),
    }
}

pub(super) fn keys_equal(left: VmValue, right: VmValue) -> Option<bool> {
    if left.tag != right.tag {
        return Some(false);
    }
    match left.tag() {
        Some(crate::vm::VmValTag::Undefined | crate::vm::VmValTag::Null) => return Some(true),
        Some(crate::vm::VmValTag::Bool) => return Some(left.as_bool() == right.as_bool()),
        Some(crate::vm::VmValTag::Int) => return Some(left.as_int() == right.as_int()),
        Some(crate::vm::VmValTag::Float) => return Some(same_value_zero(left, right)),
        Some(crate::vm::VmValTag::Obj) => {}
        None => return Some(false),
    }
    if left.as_obj() == right.as_obj() {
        return Some(true);
    }
    if primitive::is_obj_kind(left, VmObjKind::String)
        && primitive::is_obj_kind(right, VmObjKind::String)
    {
        return Some(primitive::str_eq(left, right));
    }
    if is_hashable(left) && is_hashable(right) {
        let _roots = RootGuard::new_many(&[left, right]);
        let result = object::call_method(left, "equals", &[right]);
        if error_pending() {
            return None;
        }
        return Some(primitive::truthy(result));
    }
    Some(false)
}

pub(super) fn map_entries(receiver: VmValue) -> (Vec<VmMapEntry>, usize) {
    let id = receiver.as_obj().unwrap_or_else(|| trap("expected a Map"));
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Map(map)) => (map.entries.clone(), map.size),
        _ => trap("expected a Map"),
    })
}

pub(super) fn set_entries(receiver: VmValue) -> (Vec<VmSetEntry>, usize) {
    let id = receiver.as_obj().unwrap_or_else(|| trap("expected a Set"));
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Set(set)) => (set.entries.clone(), set.size),
        _ => trap("expected a Set"),
    })
}

pub(super) fn map_find_with_hash(
    receiver: VmValue,
    key: VmValue,
    hash: u64,
) -> Option<Option<usize>> {
    let _roots = RootGuard::new_many(&[receiver, key]);
    let (entries, _) = map_entries(receiver);
    for (index, entry) in entries.into_iter().enumerate() {
        if entry.alive && entry.hash == hash && keys_equal(entry.key, key)? {
            /*
             * `equals` is user code and may mutate this map.  Never
             * return an index from the stale snapshot unless the same
             * live entry is still present.
             */
            let current = map_entries(receiver).0;
            if current.get(index).is_some_and(|current| {
                current.alive && current.hash == hash && current.key == entry.key
            }) {
                return Some(Some(index));
            }
        }
    }
    Some(None)
}

pub(super) fn map_find(receiver: VmValue, key: VmValue) -> Option<Option<usize>> {
    let key = normalize_key(key);
    let hash = key_hash(key)?;
    map_find_with_hash(receiver, key, hash)
}

pub(super) fn set_find(receiver: VmValue, value: VmValue) -> Option<Option<usize>> {
    let value = normalize_key(value);
    let hash = key_hash(value)?;
    set_find_with_hash(receiver, value, hash)
}

pub(super) fn set_find_with_hash(
    receiver: VmValue,
    value: VmValue,
    hash: u64,
) -> Option<Option<usize>> {
    let _roots = RootGuard::new_many(&[receiver, value]);
    let (entries, _) = set_entries(receiver);
    for (index, entry) in entries.into_iter().enumerate() {
        if entry.alive && entry.hash == hash && keys_equal(entry.value, value)? {
            let current = set_entries(receiver).0;
            if current.get(index).is_some_and(|current| {
                current.alive && current.hash == hash && current.value == entry.value
            }) {
                return Some(Some(index));
            }
        }
    }
    Some(None)
}

pub(super) fn map_insert(receiver: VmValue, key: VmValue, value: VmValue) -> bool {
    let key = normalize_key(key);
    let _roots = RootGuard::new_many(&[receiver, key, value]);
    let Some(hash) = key_hash(key) else {
        return false;
    };
    let Some(found) = map_find_with_hash(receiver, key, hash) else {
        return false;
    };
    let id = receiver.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Map(map) = object {
                if let Some(index) = found {
                    if let Some(entry) = map.entries.get_mut(index) {
                        entry.value = value;
                    }
                } else {
                    map.entries.push(VmMapEntry {
                        key,
                        value,
                        hash,
                        alive: true,
                    });
                    map.size += 1;
                }
            }
        });
    });
    true
}

pub(super) fn set_insert(receiver: VmValue, value: VmValue) -> bool {
    let value = normalize_key(value);
    let _roots = RootGuard::new_many(&[receiver, value]);
    let Some(hash) = key_hash(value) else {
        return false;
    };
    let Some(found) = set_find_with_hash(receiver, value, hash) else {
        return false;
    };
    if found.is_some() {
        return true;
    }
    let id = receiver.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Set(set) = object {
                set.entries.push(VmSetEntry {
                    value,
                    hash,
                    alive: true,
                });
                set.size += 1;
            }
        });
    });
    true
}

pub(super) fn empty_map() -> VmValue {
    alloc_object(HeapObject::Map(VmMap {
        entries: Vec::new(),
        size: 0,
    }))
}

pub(super) fn empty_set() -> VmValue {
    alloc_object(HeapObject::Set(VmSet {
        entries: Vec::new(),
        size: 0,
    }))
}

pub fn map_new(args: &[VmValue]) -> VmValue {
    let map = empty_map();
    let Some(source) = args.first().copied() else {
        return map;
    };
    if source.is_nullish() {
        return map;
    }
    let mut roots = RootGuard::new_many(&[map, source]);
    let values = iterable_to_array(source);
    if error_pending() {
        return map;
    }
    roots.push(values);
    for entry in array::items_snapshot(values) {
        let pair = if array::is_array_or_tuple(entry) {
            array::items_snapshot(entry)
        } else {
            trap("Map entry must be a pair");
        };
        if pair.len() < 2 {
            trap("Map entry must contain key and value");
        }
        if !map_insert(map, pair[0], pair[1]) || error_pending() {
            return map;
        }
    }
    map
}

pub fn set_new(args: &[VmValue]) -> VmValue {
    let set = empty_set();
    let Some(source) = args.first().copied() else {
        return set;
    };
    if source.is_nullish() {
        return set;
    }
    let values = iterable_to_array(source);
    if error_pending() {
        return set;
    }
    let _roots = RootGuard::new_many(&[set, values]);
    for value in array::items_snapshot(values) {
        if !set_insert(set, value) || error_pending() {
            return set;
        }
    }
    set
}

pub(super) fn compact_map(receiver: VmValue) {
    let id = receiver.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Map(map) = object {
                if map.entries.len().saturating_sub(map.size) >= 64
                    && map.entries.len().saturating_sub(map.size) >= map.size / 2
                {
                    map.entries.retain(|entry| entry.alive);
                }
            }
        });
    });
}

pub(super) fn compact_set(receiver: VmValue) {
    let id = receiver.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Set(set) = object {
                if set.entries.len().saturating_sub(set.size) >= 64
                    && set.entries.len().saturating_sub(set.size) >= set.size / 2
                {
                    set.entries.retain(|entry| entry.alive);
                }
            }
        });
    });
}

pub(super) fn map_clone(receiver: VmValue) -> VmValue {
    let (entries, _) = map_entries(receiver);
    let result = empty_map();
    let _roots = RootGuard::new_many(&[receiver, result]);
    let id = result.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Map(map) = object {
                map.entries = entries.into_iter().filter(|entry| entry.alive).collect();
                map.size = map.entries.len();
            }
        });
    });
    result
}

pub(super) fn set_clone(receiver: VmValue) -> VmValue {
    let (entries, _) = set_entries(receiver);
    let result = empty_set();
    let _roots = RootGuard::new_many(&[receiver, result]);
    let id = result.as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Set(set) = object {
                set.entries = entries.into_iter().filter(|entry| entry.alive).collect();
                set.size = set.entries.len();
            }
        });
    });
    result
}

pub(crate) fn map_entries_for_json(receiver: VmValue) -> Vec<VmMapEntry> {
    map_entries(receiver).0
}
