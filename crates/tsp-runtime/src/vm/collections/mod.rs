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
        "Map.groupBy" => {
            let items = args.first().copied().unwrap_or_else(VmValue::undefined);
            let callback = args
                .get(1)
                .copied()
                .unwrap_or_else(|| trap("Map.groupBy expects a callback"));
            let result = map_new(&[]);
            let mut roots = RootGuard::new_many(&[
                items,
                callback,
                VmValue::undefined(),
                result,
                VmValue::undefined(),
                VmValue::undefined(),
            ]);
            let source = iterable_to_array(items);
            if error_pending() {
                return VmValue::undefined();
            }
            roots.set(2, source);
            let source = roots.get(2).unwrap_or(source);
            let result = roots.get(3).unwrap_or(result);
            for (index, item) in array::items_snapshot(source).into_iter().enumerate() {
                let key = object::call_value(
                    roots.get(1).unwrap_or(callback),
                    &[item, VmValue::int(index as i64)],
                );
                if error_pending() {
                    return VmValue::undefined();
                }
                roots.set(4, key);
                let key = roots.get(4).unwrap_or(key);
                if let Some(entry_index) = map_find(result, key).flatten() {
                    let bucket = map_entries(result)
                        .0
                        .get(entry_index)
                        .filter(|entry| entry.alive)
                        .map(|entry| entry.value)
                        .unwrap_or_else(VmValue::undefined);
                    roots.set(5, bucket);
                    array::array_push(roots.get(5).unwrap_or(bucket), &[item]);
                } else if error_pending() {
                    return VmValue::undefined();
                } else {
                    let bucket = array::array_new(&[item]);
                    roots.set(5, bucket);
                    if !map_insert(result, key, bucket) || error_pending() {
                        return VmValue::undefined();
                    }
                }
            }
            result
        }
        "Set" | "Set.constructor" => set_new(args),
        _ => trap("unknown collection constructor"),
    }
}

mod iter;
mod map;
mod set;

pub(crate) use iter::*;
pub(crate) use map::*;
use set::*;
