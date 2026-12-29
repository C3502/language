//! Arrays, Map/Set, iterator values, and iterable protocol helpers.

use super::abi::{VmObjKind, VmValue};
use super::array;
use super::error::{error_pending, trap};
use super::heap::{HeapObject, RootGuard, VmIterator, VmMap, VmMapEntry, VmSet, VmSetEntry};
use super::object;
use super::primitive;
use super::{alloc_object, with_heap};

pub const ITERATOR_MODE_VALUES: u8 = 0;
pub const ITERATOR_MODE_KEYS: u8 = 1;
pub const ITERATOR_MODE_ENTRIES: u8 = 2;
pub const ITERATOR_MODE_MATCH_ALL: u8 = 4;

const ITERATOR_RESULT_TYPE: u32 = 0xFFFF_FFF0;
pub(crate) fn standard_enum(
    name: &str,
    type_id: u32,
    variants: &[&str],
    variant: u32,
    payload: &[VmValue],
) -> VmValue {
    object::enum_new_owned(name, type_id, variants, variant, payload)
}

pub(crate) fn iterator_result(yielded: bool, value: VmValue) -> VmValue {
    standard_enum(
        "IteratorResult",
        ITERATOR_RESULT_TYPE,
        &["Yield", "Done"],
        if yielded { 0 } else { 1 },
        &[value],
    )
}

fn same_value_zero(left: VmValue, right: VmValue) -> bool {
    if left.is_float() && right.is_float() {
        let a = left.as_float().unwrap_or(f64::NAN);
        let b = right.as_float().unwrap_or(f64::NAN);
        if a.is_nan() && b.is_nan() {
            return true;
        }
    }
    primitive::eq(left, right)
}

fn normalize_key(value: VmValue) -> VmValue {
    if value.is_float() && value.as_float().unwrap_or(0.0) == 0.0 {
        VmValue::float(0.0)
    } else {
        value
    }
}

fn mix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn is_hashable(value: VmValue) -> bool {
    primitive::is_obj_kind(value, VmObjKind::Object)
        && object::has_instance_method(value, "hashCode")
        && object::has_instance_method(value, "equals")
}

fn key_hash(value: VmValue) -> Option<u64> {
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
        Some(super::VmValTag::Undefined) => Some(0x1111_1111_1111_1111),
        Some(super::VmValTag::Null) => Some(0x2222_2222_2222_2222),
        Some(super::VmValTag::Bool) => {
            Some(mix64(0x300 + u64::from(value.as_bool().unwrap_or(false))))
        }
        Some(super::VmValTag::Int) => Some(mix64(value.as_int().unwrap_or_default() as u64)),
        Some(super::VmValTag::Float) => {
            let bits = primitive::float_hash_bits(value.as_float().unwrap_or(f64::NAN));
            Some(mix64(bits ^ (bits >> 32)))
        }
        Some(super::VmValTag::Obj) => {
            Some(mix64(value.as_obj().map_or(0, |id| u64::from(id.raw()))))
        }
        None => Some(0),
    }
}

fn keys_equal(left: VmValue, right: VmValue) -> Option<bool> {
    if left.tag != right.tag {
        return Some(false);
    }
    match left.tag() {
        Some(super::VmValTag::Undefined | super::VmValTag::Null) => return Some(true),
        Some(super::VmValTag::Bool) => return Some(left.as_bool() == right.as_bool()),
        Some(super::VmValTag::Int) => return Some(left.as_int() == right.as_int()),
        Some(super::VmValTag::Float) => return Some(same_value_zero(left, right)),
        Some(super::VmValTag::Obj) => {}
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

fn map_entries(receiver: VmValue) -> (Vec<VmMapEntry>, usize) {
    let id = receiver.as_obj().unwrap_or_else(|| trap("expected a Map"));
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Map(map)) => (map.entries.clone(), map.size),
        _ => trap("expected a Map"),
    })
}

fn set_entries(receiver: VmValue) -> (Vec<VmSetEntry>, usize) {
    let id = receiver.as_obj().unwrap_or_else(|| trap("expected a Set"));
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Set(set)) => (set.entries.clone(), set.size),
        _ => trap("expected a Set"),
    })
}

fn map_find_with_hash(receiver: VmValue, key: VmValue, hash: u64) -> Option<Option<usize>> {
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

fn map_find(receiver: VmValue, key: VmValue) -> Option<Option<usize>> {
    let key = normalize_key(key);
    let hash = key_hash(key)?;
    map_find_with_hash(receiver, key, hash)
}

fn set_find(receiver: VmValue, value: VmValue) -> Option<Option<usize>> {
    let value = normalize_key(value);
    let hash = key_hash(value)?;
    set_find_with_hash(receiver, value, hash)
}

fn set_find_with_hash(receiver: VmValue, value: VmValue, hash: u64) -> Option<Option<usize>> {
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

fn map_insert(receiver: VmValue, key: VmValue, value: VmValue) -> bool {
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

fn set_insert(receiver: VmValue, value: VmValue) -> bool {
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

fn empty_map() -> VmValue {
    alloc_object(HeapObject::Map(VmMap {
        entries: Vec::new(),
        size: 0,
    }))
}

fn empty_set() -> VmValue {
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

fn compact_map(receiver: VmValue) {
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

fn compact_set(receiver: VmValue) {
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

fn map_clone(receiver: VmValue) -> VmValue {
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

fn set_clone(receiver: VmValue) -> VmValue {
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

fn iterator_item(source: VmValue, index: &mut u32, mode: u8) -> Option<VmValue> {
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
        let result = super::regexp::match_all_next(snapshot.source, snapshot.aux);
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
                super::async_rt::generator_next(iterator)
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
                super::async_rt::generator_next(iterator)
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

fn iterator_step(step: VmValue) -> (bool, VmValue) {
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

fn set_like_size(other: VmValue) -> i64 {
    let size = object::member_get(other, "size");
    if error_pending() {
        return 0;
    }
    size.as_int()
        .filter(|size| *size >= 0)
        .unwrap_or_else(|| trap("set-like size must be a non-negative Int"))
}

fn set_like_has(other: VmValue, value: VmValue) -> bool {
    let result = object::call_method(other, "has", &[value]);
    primitive::truthy(result)
}

fn set_like_keys(other: VmValue) -> VmValue {
    let keys = object::call_method(other, "keys", &[]);
    if error_pending() {
        return VmValue::undefined();
    }
    iterable_to_array(keys)
}

fn set_algebra(receiver: VmValue, method: &str, other: VmValue) -> VmValue {
    let result = empty_set();
    let _roots = RootGuard::new_many(&[receiver, other, result]);
    let (entries, receiver_size) = set_entries(receiver);
    match method {
        "difference" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    if error_pending() {
                        return VmValue::undefined();
                    }
                    if !set_insert(result, entry.value) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
        }
        "intersection" => {
            let other_size = set_like_size(other);
            if error_pending() {
                return VmValue::undefined();
            }
            if receiver_size as i64 <= other_size {
                for entry in entries.into_iter().filter(|entry| entry.alive) {
                    if set_like_has(other, entry.value) {
                        if error_pending() || !set_insert(result, entry.value) {
                            return VmValue::undefined();
                        }
                    } else if error_pending() {
                        return VmValue::undefined();
                    }
                }
            } else {
                let keys = set_like_keys(other);
                if error_pending() {
                    return VmValue::undefined();
                }
                for key in array::items_snapshot(keys) {
                    if set_find(receiver, key).flatten().is_some() {
                        if error_pending() || !set_insert(result, key) {
                            return VmValue::undefined();
                        }
                    } else if error_pending() {
                        return VmValue::undefined();
                    }
                }
            }
        }
        "symmetricDifference" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    if error_pending() || !set_insert(result, entry.value) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if set_find(receiver, key).flatten().is_none() {
                    if error_pending() || !set_insert(result, key) {
                        return VmValue::undefined();
                    }
                } else if error_pending() {
                    return VmValue::undefined();
                }
            }
        }
        "union" => {
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_insert(result, entry.value) {
                    return VmValue::undefined();
                }
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if !set_insert(result, key) {
                    return VmValue::undefined();
                }
            }
        }
        _ => trap("unknown set algebra method"),
    }
    result
}

fn set_predicate(receiver: VmValue, method: &str, other: VmValue) -> VmValue {
    let _roots = RootGuard::new_many(&[receiver, other]);
    let (entries, receiver_size) = set_entries(receiver);
    let other_size = set_like_size(other);
    if error_pending() {
        return VmValue::undefined();
    }
    match method {
        "isDisjointFrom" => {
            if receiver_size as i64 <= other_size {
                for entry in entries.into_iter().filter(|entry| entry.alive) {
                    if set_like_has(other, entry.value) {
                        return if error_pending() {
                            VmValue::undefined()
                        } else {
                            VmValue::bool(false)
                        };
                    }
                    if error_pending() {
                        return VmValue::undefined();
                    }
                }
            } else {
                let keys = set_like_keys(other);
                if error_pending() {
                    return VmValue::undefined();
                }
                for key in array::items_snapshot(keys) {
                    if set_find(receiver, key).flatten().is_some() {
                        return if error_pending() {
                            VmValue::undefined()
                        } else {
                            VmValue::bool(false)
                        };
                    }
                    if error_pending() {
                        return VmValue::undefined();
                    }
                }
            }
            VmValue::bool(true)
        }
        "isSubsetOf" => {
            if receiver_size as i64 > other_size {
                return VmValue::bool(false);
            }
            for entry in entries.into_iter().filter(|entry| entry.alive) {
                if !set_like_has(other, entry.value) {
                    return if error_pending() {
                        VmValue::undefined()
                    } else {
                        VmValue::bool(false)
                    };
                }
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::bool(true)
        }
        "isSupersetOf" => {
            if (receiver_size as i64) < other_size {
                return VmValue::bool(false);
            }
            let keys = set_like_keys(other);
            if error_pending() {
                return VmValue::undefined();
            }
            for key in array::items_snapshot(keys) {
                if set_find(receiver, key).flatten().is_none() {
                    return if error_pending() {
                        VmValue::undefined()
                    } else {
                        VmValue::bool(false)
                    };
                }
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::bool(true)
        }
        _ => trap("unknown set predicate method"),
    }
}

pub fn map_method(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    match method {
        "set" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            let value = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            if map_insert(receiver, key, value) && !error_pending() {
                receiver
            } else {
                VmValue::undefined()
            }
        }
        "get" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            match map_find(receiver, key) {
                Some(Some(index)) => map_entries(receiver)
                    .0
                    .get(index)
                    .filter(|entry| entry.alive)
                    .map_or_else(VmValue::undefined, |entry| entry.value),
                Some(None) => VmValue::undefined(),
                None => VmValue::undefined(),
            }
        }
        "has" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            VmValue::bool(map_find(receiver, key).flatten().is_some())
        }
        "delete" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            let Some(index) = map_find(receiver, key).flatten() else {
                return VmValue::bool(false);
            };
            if error_pending() {
                return VmValue::undefined();
            }
            let id = receiver.as_obj().unwrap();
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Map(map) = object {
                        if let Some(entry) = map.entries.get_mut(index) {
                            entry.alive = false;
                            entry.key = VmValue::undefined();
                            entry.value = VmValue::undefined();
                            map.size = map.size.saturating_sub(1);
                        }
                    }
                });
            });
            compact_map(receiver);
            VmValue::bool(true)
        }
        "clear" => {
            let id = receiver.as_obj().unwrap();
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Map(map) = object {
                        map.entries.clear();
                        map.size = 0;
                    }
                });
            });
            VmValue::undefined()
        }
        "forEach" => {
            let cb = args
                .first()
                .copied()
                .unwrap_or_else(|| trap("Map.forEach expects a callback"));
            let _roots = RootGuard::new_many(&[receiver, cb]);
            let mut index = 0usize;
            while index < map_entries(receiver).0.len() {
                let entries = map_entries(receiver).0;
                if index >= entries.len() {
                    break;
                }
                let entry = entries[index].clone();
                index += 1;
                if !entry.alive {
                    continue;
                }
                object::call_value(cb, &[entry.value, entry.key, receiver]);
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::undefined()
        }
        "keys" => iterator_new(receiver, ITERATOR_MODE_KEYS),
        "values" => iterator_new(receiver, ITERATOR_MODE_VALUES),
        "entries" | "iterator" => iterator_new(receiver, ITERATOR_MODE_ENTRIES),
        "clone" => map_clone(receiver),
        "getOrInsert" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            if let Some(index) = map_find(receiver, key).flatten() {
                return map_entries(receiver)
                    .0
                    .get(index)
                    .filter(|entry| entry.alive)
                    .map_or_else(VmValue::undefined, |entry| entry.value);
            }
            if error_pending() {
                return VmValue::undefined();
            }
            let value = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            if map_insert(receiver, key, value) && !error_pending() {
                value
            } else {
                VmValue::undefined()
            }
        }
        "getOrInsertComputed" => {
            let key = args.first().copied().unwrap_or_else(VmValue::undefined);
            if let Some(index) = map_find(receiver, key).flatten() {
                return map_entries(receiver)
                    .0
                    .get(index)
                    .filter(|entry| entry.alive)
                    .map_or_else(VmValue::undefined, |entry| entry.value);
            }
            if error_pending() {
                return VmValue::undefined();
            }
            let callback = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            let value = object::call_value(callback, &[key]);
            if error_pending() {
                return VmValue::undefined();
            }
            if map_insert(receiver, key, value) && !error_pending() {
                value
            } else {
                VmValue::undefined()
            }
        }
        _ => trap(&format!("Map method not found: {method}")),
    }
}

pub fn set_method(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    match method {
        "add" => {
            let value = args.first().copied().unwrap_or_else(VmValue::undefined);
            if set_insert(receiver, value) && !error_pending() {
                receiver
            } else {
                VmValue::undefined()
            }
        }
        "has" => {
            let value = args.first().copied().unwrap_or_else(VmValue::undefined);
            VmValue::bool(set_find(receiver, value).flatten().is_some())
        }
        "delete" => {
            let value = args.first().copied().unwrap_or_else(VmValue::undefined);
            let Some(index) = set_find(receiver, value).flatten() else {
                return VmValue::bool(false);
            };
            if error_pending() {
                return VmValue::undefined();
            }
            let id = receiver.as_obj().unwrap();
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Set(set) = object {
                        if let Some(entry) = set.entries.get_mut(index) {
                            entry.alive = false;
                            entry.value = VmValue::undefined();
                            set.size = set.size.saturating_sub(1);
                        }
                    }
                });
            });
            compact_set(receiver);
            VmValue::bool(true)
        }
        "clear" => {
            let id = receiver.as_obj().unwrap();
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Set(set) = object {
                        set.entries.clear();
                        set.size = 0;
                    }
                });
            });
            VmValue::undefined()
        }
        "forEach" => {
            let cb = args
                .first()
                .copied()
                .unwrap_or_else(|| trap("Set.forEach expects a callback"));
            let _roots = RootGuard::new_many(&[receiver, cb]);
            let mut index = 0usize;
            while index < set_entries(receiver).0.len() {
                let entries = set_entries(receiver).0;
                if index >= entries.len() {
                    break;
                }
                let entry = entries[index].clone();
                index += 1;
                if !entry.alive {
                    continue;
                }
                object::call_value(cb, &[entry.value, entry.value, receiver]);
                if error_pending() {
                    return VmValue::undefined();
                }
            }
            VmValue::undefined()
        }
        "keys" | "values" | "iterator" => iterator_new(receiver, ITERATOR_MODE_VALUES),
        "entries" => iterator_new(receiver, ITERATOR_MODE_ENTRIES),
        "clone" => set_clone(receiver),
        "difference" | "intersection" | "symmetricDifference" | "union" => {
            let other = args.first().copied().unwrap_or_else(VmValue::undefined);
            set_algebra(receiver, method, other)
        }
        "isDisjointFrom" | "isSubsetOf" | "isSupersetOf" => {
            let other = args.first().copied().unwrap_or_else(VmValue::undefined);
            set_predicate(receiver, method, other)
        }
        _ => trap(&format!("Set method not found: {method}")),
    }
}

pub fn call_collection_method(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    if array::is_array_or_tuple(receiver) {
        if let Some(value) = array::array_extra_method(receiver, method, args) {
            return value;
        }
        if matches!(method, "keys" | "values" | "iterator" | "entries") {
            return iterator_new(
                receiver,
                match method {
                    "keys" => ITERATOR_MODE_KEYS,
                    "entries" => ITERATOR_MODE_ENTRIES,
                    _ => ITERATOR_MODE_VALUES,
                },
            );
        }
        trap("collection method not found");
    }
    if primitive::is_obj_kind(receiver, VmObjKind::Map) {
        return map_method(receiver, method, args);
    }
    if primitive::is_obj_kind(receiver, VmObjKind::Set) {
        return set_method(receiver, method, args);
    }
    if primitive::is_obj_kind(receiver, VmObjKind::String)
        && matches!(method, "keys" | "values" | "iterator" | "entries")
    {
        return iterator_new(receiver, ITERATOR_MODE_VALUES);
    }
    if primitive::is_obj_kind(receiver, VmObjKind::Iterator) {
        return match method {
            "next" => iterator_next(receiver),
            "iterator" => receiver,
            _ => trap("collection method not found"),
        };
    }
    trap("collection method not found")
}

pub fn collections_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Map" | "Map.constructor" => map_new(args),
        "Set" | "Set.constructor" => set_new(args),
        _ => trap("unknown collection constructor"),
    }
}
