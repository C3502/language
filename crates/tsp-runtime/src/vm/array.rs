//! Array and tuple operations for the safe handle VM.
//!
//! The C runtime historically split these operations across four translation
//! units.  Keeping the implementation together here makes the important
//! invariant visible: every heap borrow is a short snapshot/mutation borrow,
//! and no snapshot borrow survives a call into user code.

use super::abi::VmValue;
use super::error::{error_pending, trap};
use super::heap::{HeapObject, RootGuard};
use super::primitive;
use super::{alloc_object, with_heap, ObjId};

fn snapshot(value: VmValue) -> Option<(Vec<VmValue>, bool)> {
    let id = value.as_obj()?;
    with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Array(array)) => Some((array.items.clone(), false)),
        Some(HeapObject::Tuple(tuple)) => Some((tuple.items.clone(), tuple.is_readonly)),
        _ => None,
    })
}

pub(crate) fn is_array_or_tuple(value: VmValue) -> bool {
    snapshot(value).is_some()
}

pub(crate) fn items_snapshot(value: VmValue) -> Vec<VmValue> {
    snapshot(value)
        .map(|(items, _)| items)
        .unwrap_or_else(|| trap("expected an Array or Tuple"))
}

pub(crate) fn length(value: VmValue) -> usize {
    snapshot(value)
        .map(|(items, _)| items.len())
        .unwrap_or_else(|| trap("expected an Array or Tuple"))
}

pub(crate) fn item(value: VmValue, index: usize) -> VmValue {
    snapshot(value)
        .and_then(|(items, _)| items.get(index).copied())
        .unwrap_or_else(VmValue::undefined)
}

fn is_mutable_array(value: VmValue, message: &str) -> ObjId {
    let id = value.as_obj().unwrap_or_else(|| trap(message));
    let mutable = with_heap(|heap| {
        heap.object(id)
            .is_some_and(|object| matches!(object, HeapObject::Array(_)))
    });
    if !mutable {
        trap(message);
    }
    id
}

pub fn array_new(items: &[VmValue]) -> VmValue {
    let _roots = RootGuard::new_many(items);
    alloc_object(HeapObject::Array(super::heap::VmArray {
        items: items.to_vec(),
        regexp_match: false,
        regexp_index: i64::MIN,
        regexp_input: VmValue::undefined(),
        regexp_groups: VmValue::undefined(),
        regexp_indices: VmValue::undefined(),
    }))
}

pub fn array_push(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let id = is_mutable_array(receiver, "cannot push to a tuple");
    let _roots = RootGuard::new_many(args);
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Array(array) = object {
                if array.items.len().checked_add(args.len()).is_none() {
                    trap("array capacity overflow");
                }
                array.items.extend_from_slice(args);
            }
        });
    });
    VmValue::int(length(receiver) as i64)
}

pub fn array_pop(receiver: VmValue) -> VmValue {
    let id = is_mutable_array(receiver, "cannot pop a tuple");
    with_heap(|heap| {
        heap.with_object_mut(id, |object| match object {
            HeapObject::Array(array) => array.items.pop().unwrap_or_else(VmValue::undefined),
            _ => VmValue::undefined(),
        })
    })
    .unwrap_or_else(VmValue::undefined)
}

pub fn array_get(receiver: VmValue, index: VmValue) -> VmValue {
    let index = index
        .as_int()
        .unwrap_or_else(|| trap("array index out of bounds"));
    let items = items_snapshot(receiver);
    if index < 0 || index as usize >= items.len() {
        trap("array index out of bounds");
    }
    items[index as usize]
}

pub fn array_set(receiver: VmValue, index: VmValue, value: VmValue) {
    let index = index
        .as_int()
        .unwrap_or_else(|| trap("array index out of bounds"));
    let id = receiver
        .as_obj()
        .unwrap_or_else(|| trap("value is not index-writable"));
    let (is_array, readonly, len) = with_heap(|heap| match heap.object(id) {
        Some(HeapObject::Array(array)) => (true, false, array.items.len()),
        Some(HeapObject::Tuple(tuple)) => (false, tuple.is_readonly, tuple.items.len()),
        _ => (false, false, 0),
    });
    if !is_array && readonly {
        trap("cannot assign to a readonly tuple");
    }
    if !is_array && !readonly {
        if index < 0 || index as usize >= len {
            trap("tuple index out of bounds");
        }
    } else if is_array && (index < 0 || index as usize >= len) {
        trap("array index out of bounds");
    } else if !is_array {
        trap("value is not index-writable");
    }
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| match object {
            HeapObject::Array(array) => array.items[index as usize] = value,
            HeapObject::Tuple(tuple) => tuple.items[index as usize] = value,
            _ => {}
        });
    });
}

fn normalize_index(index: i64, len: usize) -> usize {
    let len = len as i64;
    let index = if index < 0 {
        len.saturating_add(index)
    } else {
        index
    };
    index.clamp(0, len) as usize
}

pub fn array_at(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let mut index = args
        .first()
        .and_then(|value| value.as_int())
        .unwrap_or(0i64);
    let len = length(receiver) as i64;
    if index < 0 {
        index = index.saturating_add(len);
    }
    if index < 0 || index >= len {
        VmValue::undefined()
    } else {
        item(receiver, index as usize)
    }
}

pub fn array_map(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let cb = args
        .first()
        .copied()
        .unwrap_or_else(|| trap("Array.map expects a callback"));
    let count = length(receiver);
    let result = RootGuard::new(array_new(&[]));
    let receiver_root = RootGuard::new(receiver);
    let cb_root = RootGuard::new(cb);
    for index in 0..count {
        let value = item(receiver_root.get(0).unwrap_or(receiver), index);
        let call_args = [
            value,
            VmValue::int(index as i64),
            receiver_root.get(0).unwrap_or(receiver),
        ];
        let mapped = super::object::call_value(cb_root.get(0).unwrap_or(cb), &call_args);
        if error_pending() {
            return VmValue::undefined();
        }
        let result_value = result.get(0).unwrap();
        array_push(result_value, &[mapped]);
    }
    result.get(0).unwrap()
}

pub fn array_filter(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let cb = args
        .first()
        .copied()
        .unwrap_or_else(|| trap("Array.filter expects a callback"));
    let count = length(receiver);
    let result = RootGuard::new(array_new(&[]));
    let receiver_root = RootGuard::new(receiver);
    let cb_root = RootGuard::new(cb);
    for index in 0..count {
        let value = item(receiver_root.get(0).unwrap_or(receiver), index);
        let call_args = [
            value,
            VmValue::int(index as i64),
            receiver_root.get(0).unwrap_or(receiver),
        ];
        let keep = super::object::call_value(cb_root.get(0).unwrap_or(cb), &call_args);
        if error_pending() {
            return VmValue::undefined();
        }
        if primitive::truthy(keep) {
            array_push(result.get(0).unwrap(), &[value]);
        }
    }
    result.get(0).unwrap()
}

pub fn array_slice(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let items = items_snapshot(receiver);
    let start = args
        .first()
        .and_then(|value| value.as_int())
        .map_or(0, |v| normalize_index(v, items.len()));
    let end = args
        .get(1)
        .and_then(|value| value.as_int())
        .map_or(items.len(), |v| normalize_index(v, items.len()))
        .max(start);
    array_new(&items[start..end])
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

fn strict_equal(left: VmValue, right: VmValue) -> bool {
    if left.is_obj()
        && right.is_obj()
        && left.as_obj() != right.as_obj()
        && !(primitive::is_obj_kind(left, super::VmObjKind::String)
            && primitive::is_obj_kind(right, super::VmObjKind::String))
    {
        return false;
    }
    primitive::eq(left, right)
}

pub fn array_includes(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let items = items_snapshot(receiver);
    let needle = args.first().copied().unwrap_or_else(VmValue::undefined);
    let mut start = args.get(1).and_then(|value| value.as_int()).unwrap_or(0);
    if start < 0 {
        start = (items.len() as i64).saturating_add(start);
    }
    let start = start.max(0) as usize;
    VmValue::bool(
        items
            .iter()
            .skip(start)
            .any(|value| same_value_zero(*value, needle)),
    )
}

pub fn array_index_of(
    receiver: VmValue,
    args: &[VmValue],
    reverse: bool,
    same_zero: bool,
) -> VmValue {
    let items = items_snapshot(receiver);
    let needle = args.first().copied().unwrap_or_else(VmValue::undefined);
    let len = items.len() as i64;
    if reverse && len == 0 {
        return VmValue::int(-1);
    }
    let mut index = if reverse { len - 1 } else { 0 };
    if let Some(value) = args.get(1).and_then(|value| value.as_int()) {
        index = if value < 0 {
            len.saturating_add(value)
        } else {
            value
        };
    }
    if reverse {
        index = index.min(len.saturating_sub(1));
    } else {
        index = index.max(0);
    }
    while index >= 0 && index < len {
        let equal = if same_zero {
            same_value_zero(items[index as usize], needle)
        } else {
            strict_equal(items[index as usize], needle)
        };
        if equal {
            return VmValue::int(index);
        }
        index += if reverse { -1 } else { 1 };
    }
    VmValue::int(-1)
}

pub fn array_join(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let mut roots = RootGuard::new_many(&[
        receiver,
        args.first().copied().unwrap_or_else(VmValue::undefined),
    ]);
    let separator = if roots.get(1).unwrap().is_nullish() {
        primitive::str_from_str(",")
    } else {
        primitive::to_string(roots.get(1).unwrap())
    };
    roots.push(separator);
    let sep_bytes = primitive::as_string_bytes(separator).unwrap_or_default();
    let count = length(receiver);
    let mut out = Vec::new();
    for index in 0..count {
        if index > 0 {
            out.extend_from_slice(&sep_bytes);
        }
        let value = item(receiver, index);
        if value.is_nullish() {
            continue;
        }
        roots.push(value);
        let text = primitive::value_to_string(value);
        out.extend_from_slice(&text);
    }
    primitive::str_from_bytes(&out)
}

fn ensure_mutable(receiver: VmValue) -> ObjId {
    is_mutable_array(receiver, "cannot mutate a readonly tuple")
}

fn to_reversed(receiver: VmValue) -> VmValue {
    let items = items_snapshot(receiver);
    let result = array_new(&[]);
    let roots = RootGuard::new_many(&[receiver, result]);
    for value in items.into_iter().rev() {
        array_push(roots.get(1).unwrap(), &[value]);
    }
    roots.get(1).unwrap()
}

fn compare_values(comparator: VmValue, left: VmValue, right: VmValue) -> i32 {
    if comparator.is_nullish() {
        let (order, unordered) = primitive::cmp_for_sort(left, right);
        return if unordered { 0 } else { order };
    }
    let _roots = RootGuard::new_many(&[comparator, left, right]);
    let result = super::object::call_value(comparator, &[left, right]);
    if error_pending() {
        return 0;
    }
    let (order, unordered) = primitive::ordering_comparison_for_sort(result);
    if unordered {
        0
    } else {
        order
    }
}

fn sort(receiver: VmValue, args: &[VmValue], copy: bool) -> VmValue {
    if !copy {
        let _ = ensure_mutable(receiver);
    }
    let receiver_root = RootGuard::new(receiver);
    let mut values = items_snapshot(receiver);
    let _values_root = RootGuard::new_many(&values);
    let comparator = args.first().copied().unwrap_or_else(VmValue::undefined);
    for index in 1..values.len() {
        let mut cursor = index;
        while cursor > 0 {
            let order = compare_values(comparator, values[cursor - 1], values[cursor]);
            if error_pending() {
                return VmValue::undefined();
            }
            if order <= 0 {
                break;
            }
            values.swap(cursor - 1, cursor);
            cursor -= 1;
        }
    }
    if copy {
        array_new(&values)
    } else {
        let id = receiver_root.get(0).unwrap().as_obj().unwrap();
        with_heap(|heap| {
            let _ = heap.with_object_mut(id, |object| {
                if let HeapObject::Array(array) = object {
                    array.items = values.clone();
                }
            });
        });
        receiver
    }
}

fn splice(receiver: VmValue, args: &[VmValue], copy: bool) -> VmValue {
    if !copy {
        let _ = ensure_mutable(receiver);
    }
    let old = items_snapshot(receiver);
    let start = match args.first() {
        None => 0,
        Some(value) if value.is_nullish() => 0,
        Some(value) => value
            .as_int()
            .map(|index| normalize_index(index, old.len()))
            .unwrap_or_else(|| trap("splice start must be an Int")),
    };
    let remove = if args.is_empty() {
        0
    } else {
        match args.get(1) {
            None => old.len() - start,
            Some(value) if value.is_nullish() => 0,
            Some(value) => value
                .as_int()
                .map(|count| count.max(0) as usize)
                .unwrap_or_else(|| trap("splice count must be an Int"))
                .min(old.len() - start),
        }
    };
    let mut roots = RootGuard::new_many(&[receiver]);
    for value in args.iter().copied().skip(2) {
        roots.push(value);
    }
    let removed = array_new(&old[start..start + remove]);
    roots.push(removed);
    let mut created = old[..start].to_vec();
    created.extend_from_slice(args.get(2..).unwrap_or(&[]));
    created.extend_from_slice(&old[start + remove..]);
    if copy {
        return array_new(&created);
    }
    let id = roots.get(0).unwrap().as_obj().unwrap();
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Array(array) = object {
                array.items = created;
            }
        });
    });
    removed
}

fn clamp_mut_index(index: VmValue, len: usize) -> usize {
    index
        .as_int()
        .map(|value| normalize_index(value, len))
        .unwrap_or(0)
}

fn with_value(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let index = args
        .first()
        .and_then(|value| value.as_int())
        .unwrap_or_else(|| trap("with expects an Int index"));
    let items = items_snapshot(receiver);
    let index = if index < 0 {
        items.len() as i64 + index
    } else {
        index
    };
    if index < 0 || index >= items.len() as i64 {
        trap("array index out of bounds");
    }
    let mut made = items;
    made[index as usize] = args.get(1).copied().unwrap_or_else(VmValue::undefined);
    array_new(&made)
}

fn fill(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let id = ensure_mutable(receiver);
    let len = length(receiver);
    let value = args.first().copied().unwrap_or_else(VmValue::undefined);
    let start = args.get(1).copied().map_or(0, |v| clamp_mut_index(v, len));
    let end = args
        .get(2)
        .copied()
        .map_or(len, |v| clamp_mut_index(v, len));
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Array(array) = object {
                let lower = start.min(array.items.len());
                let upper = end.min(array.items.len());
                for item in array.items[lower..upper].iter_mut() {
                    *item = value;
                }
            }
        });
    });
    receiver
}

fn copy_within(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let id = ensure_mutable(receiver);
    let items = items_snapshot(receiver);
    let len = items.len();
    let target = args.first().copied().map_or(0, |v| clamp_mut_index(v, len));
    let start = args.get(1).copied().map_or(0, |v| clamp_mut_index(v, len));
    let end = args
        .get(2)
        .copied()
        .map_or(len, |v| clamp_mut_index(v, len));
    let amount = end.saturating_sub(start).min(len.saturating_sub(target));
    let copied: Vec<VmValue> = items[start..start + amount].to_vec();
    let _roots = RootGuard::new_many(&copied);
    with_heap(|heap| {
        let _ = heap.with_object_mut(id, |object| {
            if let HeapObject::Array(array) = object {
                for (offset, value) in copied.iter().copied().enumerate() {
                    if target + offset < array.items.len() {
                        array.items[target + offset] = value;
                    }
                }
            }
        });
    });
    receiver
}

fn concat(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let mut values = items_snapshot(receiver);
    let _roots = RootGuard::new_many(args);
    for value in args.iter().copied() {
        if is_array_or_tuple(value) {
            values.extend(items_snapshot(value));
        } else {
            values.push(value);
        }
    }
    array_new(&values)
}

fn flat_append(value: VmValue, depth: i64, unlimited: bool, result: VmValue) {
    if !unlimited && depth == 0 {
        array_push(result, &[value]);
        return;
    }
    if is_array_or_tuple(value) {
        let items = items_snapshot(value);
        let next_depth = depth.saturating_sub(1);
        for item in items {
            flat_append(item, next_depth, unlimited, result);
        }
    } else {
        array_push(result, &[value]);
    }
}

fn flat(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let mut depth = -1;
    if let Some(value) = args.first() {
        if !value.is_nullish() {
            depth = value
                .as_int()
                .unwrap_or_else(|| trap("flat depth must be an Int"));
        }
    }
    if depth < -1 {
        trap("flat depth must be non-negative");
    }
    let result = array_new(&[]);
    let _roots = RootGuard::new_many(&[receiver, result]);
    for item in items_snapshot(receiver) {
        flat_append(item, depth, depth < 0, result);
    }
    result
}

fn flat_map(receiver: VmValue, args: &[VmValue]) -> VmValue {
    let cb = args
        .first()
        .copied()
        .unwrap_or_else(|| trap("flatMap expects a callback"));
    let result = array_new(&[]);
    let mut roots = RootGuard::new_many(&[receiver, cb, result]);
    let count = length(receiver);
    for index in 0..count {
        let value = item(receiver, index);
        let mapped = super::object::call_value(cb, &[value, VmValue::int(index as i64), receiver]);
        if error_pending() {
            return VmValue::undefined();
        }
        roots.push(mapped);
        flat_append(mapped, 1, false, result);
    }
    result
}

fn callback_methods(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    let cb = args
        .first()
        .copied()
        .unwrap_or_else(|| trap("array callback method expects a callback"));
    let reverse = matches!(method, "findLast" | "findLastIndex");
    let wants_index = matches!(method, "findIndex" | "findFirstIndex" | "findLastIndex");
    let wants_value = !wants_index && !matches!(method, "forEach" | "every" | "some");
    let count = length(receiver);
    let mut roots = RootGuard::new_many(&[receiver, cb]);
    let mut every = true;
    let mut some = false;
    let mut found = VmValue::undefined();
    let mut found_index = -1i64;
    for step in 0..count {
        let index = if reverse { count - 1 - step } else { step };
        let value = item(receiver, index);
        roots.push(value);
        let result = super::object::call_value(cb, &[value, VmValue::int(index as i64), receiver]);
        if error_pending() {
            return VmValue::undefined();
        }
        let truthy = primitive::truthy(result);
        if method == "every" && !truthy {
            every = false;
            break;
        }
        if method == "some" && truthy {
            some = true;
            break;
        }
        if wants_value && truthy {
            found = value;
            break;
        }
        if wants_index && truthy {
            found_index = index as i64;
            break;
        }
    }
    match method {
        "forEach" => VmValue::undefined(),
        "every" => VmValue::bool(every),
        "some" => VmValue::bool(some),
        _ if wants_value => found,
        _ => VmValue::int(found_index),
    }
}

fn reduce(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    let cb = args
        .first()
        .copied()
        .unwrap_or_else(|| trap("reduce expects a callback"));
    let items = items_snapshot(receiver);
    let reverse = method == "reduceRight";
    let (accumulator, first) = if let Some(initial) = args.get(1).copied() {
        (initial, 0usize)
    } else if items.is_empty() {
        trap("reduce of empty array with no initial value")
    } else if reverse {
        (items[items.len() - 1], 1)
    } else {
        (items[0], 1)
    };
    let mut roots = RootGuard::new_many(&[receiver, cb, accumulator]);
    let _items_root = RootGuard::new_many(&items);
    for step in first..items.len() {
        let index = if reverse {
            items.len() - 1 - step
        } else {
            step
        };
        let accumulator = roots.get(2).unwrap_or(VmValue::undefined());
        let value = items[index];
        let result = super::object::call_value(
            cb,
            &[accumulator, value, VmValue::int(index as i64), receiver],
        );
        if error_pending() {
            return VmValue::undefined();
        }
        roots.set(2, result);
    }
    roots.get(2).unwrap_or_else(VmValue::undefined)
}

pub fn array_method(receiver: VmValue, method: &str, args: &[VmValue]) -> VmValue {
    match method {
        "at" => array_at(receiver, args),
        "push" => array_push(receiver, args),
        "pop" => array_pop(receiver),
        "map" => array_map(receiver, args),
        "filter" => array_filter(receiver, args),
        "slice" => array_slice(receiver, args),
        "includes" => array_includes(receiver, args),
        "firstIndexOf" => array_index_of(receiver, args, false, true),
        "indexOf" => array_index_of(receiver, args, false, false),
        "lastIndexOf" => array_index_of(receiver, args, true, false),
        "join" => array_join(receiver, args),
        "reverse" => {
            let id = ensure_mutable(receiver);
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Array(array) = object {
                        array.items.reverse();
                    }
                });
            });
            receiver
        }
        "toReversed" => to_reversed(receiver),
        "sort" => sort(receiver, args, false),
        "toSorted" => sort(receiver, args, true),
        "splice" => splice(receiver, args, false),
        "toSpliced" => splice(receiver, args, true),
        "shift" => {
            let id = ensure_mutable(receiver);
            with_heap(|heap| {
                heap.with_object_mut(id, |object| match object {
                    HeapObject::Array(array) => {
                        array
                            .items
                            .first()
                            .copied()
                            .map_or_else(VmValue::undefined, |first| {
                                array.items.remove(0);
                                first
                            })
                    }
                    _ => VmValue::undefined(),
                })
            })
            .unwrap_or_else(VmValue::undefined)
        }
        "unshift" => {
            let id = ensure_mutable(receiver);
            let _roots = RootGuard::new_many(args);
            with_heap(|heap| {
                let _ = heap.with_object_mut(id, |object| {
                    if let HeapObject::Array(array) = object {
                        let mut items = args.to_vec();
                        items.extend_from_slice(&array.items);
                        array.items = items;
                    }
                });
            });
            VmValue::int(length(receiver) as i64)
        }
        "with" => with_value(receiver, args),
        "fill" => fill(receiver, args),
        "copyWithin" => copy_within(receiver, args),
        "concat" => concat(receiver, args),
        "flat" => flat(receiver, args),
        "flatMap" => flat_map(receiver, args),
        "clone" => array_new(&items_snapshot(receiver)),
        "forEach" | "every" | "some" | "find" | "findFirst" | "findIndex" | "findFirstIndex"
        | "findLast" | "findLastIndex" => callback_methods(receiver, method, args),
        "reduce" | "reduceRight" => reduce(receiver, method, args),
        _ => trap("array method not found"),
    }
}

/// Compatibility entry point mirroring the old `tsp_array_extra_method`
/// boolean/out-parameter shape.
pub fn array_extra_method(receiver: VmValue, method: &str, args: &[VmValue]) -> Option<VmValue> {
    let known = matches!(
        method,
        "at" | "push"
            | "pop"
            | "map"
            | "filter"
            | "slice"
            | "includes"
            | "firstIndexOf"
            | "indexOf"
            | "lastIndexOf"
            | "join"
            | "reverse"
            | "toReversed"
            | "sort"
            | "toSorted"
            | "splice"
            | "toSpliced"
            | "shift"
            | "unshift"
            | "with"
            | "fill"
            | "copyWithin"
            | "concat"
            | "flat"
            | "flatMap"
            | "clone"
            | "forEach"
            | "every"
            | "some"
            | "find"
            | "findFirst"
            | "findIndex"
            | "findFirstIndex"
            | "findLast"
            | "findLastIndex"
            | "reduce"
            | "reduceRight"
    );
    known.then(|| array_method(receiver, method, args))
}
