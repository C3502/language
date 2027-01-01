//! Primitive values, checked arithmetic, comparisons, formatting, and strings.

use std::cell::RefCell;
use std::cmp::Ordering;

use crate::core::{date, float_fmt, int_fmt, math, string, wtf8};

use super::abi::{VmObjKind, VmValTag, VmValue};
use super::error::trap;
use super::heap::{HeapObject, RootGuard, VmArray, VmString};
use super::{with_heap, with_runtime};

thread_local! {
    static FORMAT_ACTIVE: RefCell<Vec<super::ObjId>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn reset_format_state() {
    FORMAT_ACTIVE.with(|active| active.borrow_mut().clear());
}

fn expect_int(value: VmValue) -> i64 {
    if let Some(value) = value.as_int() {
        return value;
    }
    if let Some(value) = value.as_float() {
        if value.is_finite()
            && value.fract() == 0.0
            && value >= i64::MIN as f64
            && value <= i64::MAX as f64
        {
            return value as i64;
        }
    }
    trap("expected an Int value")
}

fn expect_double(value: VmValue) -> f64 {
    if let Some(value) = value.as_float() {
        value
    } else if let Some(value) = value.as_int() {
        value as f64
    } else {
        trap("expected a Float value")
    }
}

pub fn iadd(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int(
        expect_int(left)
            .checked_add(expect_int(right))
            .unwrap_or_else(|| trap("integer overflow in addition")),
    )
}

pub fn isub(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int(
        expect_int(left)
            .checked_sub(expect_int(right))
            .unwrap_or_else(|| trap("integer overflow in subtraction")),
    )
}

pub fn imul(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int(
        expect_int(left)
            .checked_mul(expect_int(right))
            .unwrap_or_else(|| trap("integer overflow in multiplication")),
    )
}

pub fn idiv(left: VmValue, right: VmValue) -> VmValue {
    let left = expect_int(left);
    let right = expect_int(right);
    if right == 0 {
        trap("division by zero");
    }
    if left == i64::MIN && right == -1 {
        trap("integer overflow in division");
    }
    VmValue::int(left / right)
}

pub fn irem(left: VmValue, right: VmValue) -> VmValue {
    let left = expect_int(left);
    let right = expect_int(right);
    if right == 0 {
        trap("division by zero");
    }
    if left == i64::MIN && right == -1 {
        return VmValue::int(0);
    }
    VmValue::int(left % right)
}

pub fn ipow(left: VmValue, right: VmValue) -> VmValue {
    let mut base = expect_int(left);
    let mut exponent = expect_int(right);
    if exponent < 0 {
        trap("negative exponent in integer power");
    }
    let mut result = 1i64;
    while exponent > 0 {
        if exponent & 1 != 0 {
            result = result
                .checked_mul(base)
                .unwrap_or_else(|| trap("integer overflow in exponentiation"));
        }
        exponent >>= 1;
        if exponent > 0 {
            base = base
                .checked_mul(base)
                .unwrap_or_else(|| trap("integer overflow in exponentiation"));
        }
    }
    VmValue::int(result)
}

pub fn ineg(value: VmValue) -> VmValue {
    let value = expect_int(value);
    if value == i64::MIN {
        trap("integer overflow in negation");
    }
    VmValue::int(-value)
}

pub fn bitand(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int((expect_int(left) as u64 & expect_int(right) as u64) as i64)
}

pub fn bitor(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int((expect_int(left) as u64 | expect_int(right) as u64) as i64)
}

pub fn bitxor(left: VmValue, right: VmValue) -> VmValue {
    VmValue::int((expect_int(left) as u64 ^ expect_int(right) as u64) as i64)
}

pub fn bitnot(value: VmValue) -> VmValue {
    VmValue::int(!(expect_int(value) as u64) as i64)
}

fn expect_shift_count(value: VmValue) -> u32 {
    let count = expect_int(value);
    if !(0..64).contains(&count) {
        trap("shift count out of range");
    }
    count as u32
}

pub fn shl(value: VmValue, count: VmValue) -> VmValue {
    VmValue::int((expect_int(value) as u64).wrapping_shl(expect_shift_count(count)) as i64)
}

pub fn shr(value: VmValue, count: VmValue) -> VmValue {
    VmValue::int(expect_int(value) >> expect_shift_count(count))
}

pub fn ushr(value: VmValue, count: VmValue) -> VmValue {
    VmValue::int((expect_int(value) as u64 >> expect_shift_count(count)) as i64)
}

pub fn fadd(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(expect_double(left) + expect_double(right))
}

pub fn fsub(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(expect_double(left) - expect_double(right))
}

pub fn fmul(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(expect_double(left) * expect_double(right))
}

pub fn fdiv(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(expect_double(left) / expect_double(right))
}

pub fn frem(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(expect_double(left) % expect_double(right))
}

pub fn fpow(left: VmValue, right: VmValue) -> VmValue {
    VmValue::float(math::pow(expect_double(left), expect_double(right)))
}

pub fn fneg(value: VmValue) -> VmValue {
    VmValue::float(-expect_double(value))
}

pub fn float_hash_bits(value: f64) -> u64 {
    if value.is_nan() {
        return 0x7ff8_0000_0000_0000;
    }
    if value == 0.0 {
        return 0;
    }
    value.to_bits()
}

pub fn float_hash_code(value: f64) -> i64 {
    let bits = float_hash_bits(value);
    (bits ^ (bits >> 32)) as i64
}

pub fn string_hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn truthy(value: VmValue) -> bool {
    match value.tag() {
        Some(VmValTag::Undefined | VmValTag::Null) => false,
        Some(VmValTag::Bool) => value.as_bool().unwrap_or(false),
        Some(VmValTag::Int) => value.as_int().unwrap_or(0) != 0,
        Some(VmValTag::Float) => {
            let value = value.as_float().unwrap_or(0.0);
            value != 0.0 && !value.is_nan()
        }
        Some(VmValTag::Obj) => match object_snapshot(value) {
            Some(HeapObject::String(string)) => !string.bytes.is_empty(),
            Some(_) => true,
            None => false,
        },
        None => false,
    }
}

pub fn is_nullish(value: VmValue) -> bool {
    value.is_nullish()
}

pub fn is_obj_kind(value: VmValue, kind: VmObjKind) -> bool {
    object_snapshot(value).is_some_and(|object| object.kind() == kind)
}

pub fn eq(left: VmValue, right: VmValue) -> bool {
    if left.tag != right.tag {
        return false;
    }
    match left.tag() {
        Some(VmValTag::Undefined | VmValTag::Null) => true,
        Some(VmValTag::Bool) => left.as_bool() == right.as_bool(),
        Some(VmValTag::Int) => left.as_int() == right.as_int(),
        Some(VmValTag::Float) => {
            let left = left.as_float().unwrap_or(f64::NAN);
            let right = right.as_float().unwrap_or(f64::NAN);
            !left.is_nan() && !right.is_nan() && left == right
        }
        Some(VmValTag::Obj) => eq_objects(left, right),
        None => false,
    }
}

fn eq_objects(left: VmValue, right: VmValue) -> bool {
    let Some(left_id) = left.as_obj() else {
        return false;
    };
    let Some(right_id) = right.as_obj() else {
        return false;
    };
    if left_id == right_id {
        return true;
    }
    let Some(left_object) = object_snapshot(left) else {
        return false;
    };
    let Some(right_object) = object_snapshot(right) else {
        return false;
    };
    match (&left_object, &right_object) {
        (HeapObject::String(_), HeapObject::String(_)) => str_eq(left, right),
        (HeapObject::Date(left), HeapObject::Date(right)) => {
            left.milliseconds == right.milliseconds
        }
        (HeapObject::Builtin(left), HeapObject::Builtin(right))
            if left.name == "Process" && right.name == "Process" =>
        {
            true
        }
        (HeapObject::Enum(left_enum), HeapObject::Enum(right_enum)) => {
            if left_enum.meta_id != right_enum.meta_id
                || left_enum.variant != right_enum.variant
                || left_enum.payload.len() != right_enum.payload.len()
            {
                return false;
            }
            let _roots = RootGuard::new_many(&[left, right]);
            left_enum
                .payload
                .iter()
                .zip(&right_enum.payload)
                .all(|(left, right)| eq(*left, *right))
        }
        (HeapObject::Object(_), _) if super::object::has_instance_method(left, "equals") => {
            let _roots = RootGuard::new_many(&[left, right]);
            truthy(super::object::call_method(left, "equals", &[right]))
        }
        _ => false,
    }
}

pub(crate) fn cmp_for_sort(left: VmValue, right: VmValue) -> (i32, bool) {
    if let (Some(left), Some(right)) = (left.as_int(), right.as_int()) {
        return (ordering_to_i32(left.cmp(&right)), false);
    }
    if let (Some(left), Some(right)) = (left.as_float(), right.as_float()) {
        if left.is_nan() || right.is_nan() {
            return (0, true);
        }
        return (
            ordering_to_i32(left.partial_cmp(&right).unwrap_or(Ordering::Equal)),
            false,
        );
    }
    if is_obj_kind(left, VmObjKind::String) && is_obj_kind(right, VmObjKind::String) {
        return (str_cmp(left, right), false);
    }
    if let (Some(HeapObject::Date(left)), Some(HeapObject::Date(right))) =
        (object_snapshot(left), object_snapshot(right))
    {
        if left.milliseconds.is_nan() || right.milliseconds.is_nan() {
            return (0, true);
        }
        return (
            ordering_to_i32(
                left.milliseconds
                    .partial_cmp(&right.milliseconds)
                    .unwrap_or(Ordering::Equal),
            ),
            false,
        );
    }
    if is_obj_kind(left, VmObjKind::Object) && super::object::has_instance_method(left, "compareTo")
    {
        let _roots = RootGuard::new_many(&[left, right]);
        let result = super::object::call_method(left, "compareTo", &[right]);
        if let Some(result) = result.as_int() {
            return (result.signum() as i32, false);
        }
        return ordering_comparison_for_sort(result);
    }
    trap("values are not comparable")
}

fn ordering_to_i32(ordering: Ordering) -> i32 {
    match ordering {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

pub(crate) fn ordering_comparison_for_sort(value: VmValue) -> (i32, bool) {
    let Some(HeapObject::Enum(enumeration)) = object_snapshot(value) else {
        trap("compareTo must return an Ordering value")
    };
    let variant_name = with_runtime(|runtime| {
        runtime
            .enums
            .get(&enumeration.meta_id)
            .and_then(|meta| meta.variants.get(enumeration.variant as usize).cloned())
    });
    match variant_name.as_deref() {
        Some("Less") => (-1, false),
        Some("Equal") => (0, false),
        Some("Greater") => (1, false),
        Some("Unordered") => (0, true),
        _ => match enumeration.variant {
            0 => (-1, false),
            1 => (0, false),
            2 => (1, false),
            _ => (0, true),
        },
    }
}

pub fn lt(left: VmValue, right: VmValue) -> VmValue {
    let (order, unordered) = cmp_for_sort(left, right);
    VmValue::bool(!unordered && order < 0)
}

pub fn le(left: VmValue, right: VmValue) -> VmValue {
    let (order, unordered) = cmp_for_sort(left, right);
    VmValue::bool(!unordered && order <= 0)
}

pub fn gt(left: VmValue, right: VmValue) -> VmValue {
    let (order, unordered) = cmp_for_sort(left, right);
    VmValue::bool(!unordered && order > 0)
}

pub fn ge(left: VmValue, right: VmValue) -> VmValue {
    let (order, unordered) = cmp_for_sort(left, right);
    VmValue::bool(!unordered && order >= 0)
}

fn object_snapshot(value: VmValue) -> Option<HeapObject> {
    let id = value.as_obj()?;
    with_heap(|heap| heap.object(id).cloned())
}

pub(crate) fn as_string_bytes(value: VmValue) -> Option<Vec<u8>> {
    match object_snapshot(value) {
        Some(HeapObject::String(string)) => Some(string.bytes),
        _ => None,
    }
}

fn expect_string(value: VmValue) -> VmString {
    match object_snapshot(value) {
        Some(HeapObject::String(string)) => string,
        _ => trap("expected a String value"),
    }
}

pub fn str_from_bytes(bytes: &[u8]) -> VmValue {
    let units = wtf8::decode(bytes);
    let utf16_len = wtf8::to_utf16(&units).len();
    let canonical = wtf8::encode(&units);
    super::alloc_object(HeapObject::String(VmString {
        bytes: canonical,
        utf16_len,
    }))
}

pub fn str_from_str(value: &str) -> VmValue {
    str_from_bytes(value.as_bytes())
}

pub fn str_from_utf16_units(units: &[u16]) -> VmValue {
    super::alloc_object(HeapObject::String(VmString {
        bytes: string::utf16_to_wtf8(units),
        utf16_len: units.len(),
    }))
}

pub fn str_concat(left: VmValue, right: VmValue) -> VmValue {
    let mut roots = RootGuard::new_many(&[left, right]);
    let left = to_string(roots.get(0).unwrap_or(left));
    let left_index = roots.push(left);
    let right = to_string(roots.get(1).unwrap_or(right));
    let right_index = roots.push(right);
    let mut units = wtf8::to_utf16(&wtf8::decode(
        &as_string_bytes(roots.get(left_index).unwrap_or(left)).unwrap_or_default(),
    ));
    units.extend(wtf8::to_utf16(&wtf8::decode(
        &as_string_bytes(roots.get(right_index).unwrap_or(right)).unwrap_or_default(),
    )));
    str_from_utf16_units(&units)
}

pub fn str_eq(left: VmValue, right: VmValue) -> bool {
    let Some(left) = object_snapshot(left) else {
        return false;
    };
    let Some(right) = object_snapshot(right) else {
        return false;
    };
    match (left, right) {
        (HeapObject::String(left), HeapObject::String(right)) => {
            left.utf16_len == right.utf16_len && left.bytes == right.bytes
        }
        _ => false,
    }
}

pub fn str_cmp(left: VmValue, right: VmValue) -> i32 {
    let left = expect_string(left);
    let right = expect_string(right);
    if left.bytes.is_ascii() && right.bytes.is_ascii() {
        return ordering_to_i32(left.bytes.cmp(&right.bytes));
    }
    match string::compare(&left.bytes, &right.bytes) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

pub fn str_utf16_len(value: VmValue) -> usize {
    expect_string(value).utf16_len
}

pub fn str_index(value: VmValue, index: VmValue) -> VmValue {
    let index = index
        .as_int()
        .unwrap_or_else(|| trap("string index must be an Int"));
    let text = expect_string(value);
    if index < 0 || index as usize >= text.utf16_len {
        trap("string index out of bounds");
    }
    let bytes = string::utf16_code_unit_at(&text.bytes, index as usize)
        .unwrap_or_else(|| trap("string index out of bounds"));
    str_from_bytes(&bytes)
}

pub fn str_slice_units(value: VmValue, start: i64, end: i64) -> VmValue {
    let text = expect_string(value);
    str_from_bytes(&string::utf16_slice(&text.bytes, start, Some(end)))
}

pub fn str_char_code_at(value: VmValue, index: i64) -> Option<u32> {
    let text = expect_string(value);
    if index < 0 || index as usize >= text.utf16_len {
        return None;
    }
    string::utf16_code_unit_at(&text.bytes, index as usize).map(|bytes| {
        wtf8::to_utf16(&wtf8::decode(&bytes))
            .first()
            .copied()
            .unwrap_or(0) as u32
    })
}

pub fn str_code_point_count(value: VmValue) -> usize {
    let text = expect_string(value);
    wtf8::decode(&text.bytes).len()
}

pub fn value_to_string(value: VmValue) -> Vec<u8> {
    let _root = RootGuard::new(value);
    let mut output = Vec::new();
    format_value_into(value, &mut output);
    output
}

pub fn to_string(value: VmValue) -> VmValue {
    if is_obj_kind(value, VmObjKind::String) {
        return value;
    }
    let _root = RootGuard::new(value);
    str_from_bytes(&value_to_string(value))
}

fn format_value_into(value: VmValue, output: &mut Vec<u8>) {
    match value.tag() {
        Some(VmValTag::Undefined) => output.extend_from_slice(b"undefined"),
        Some(VmValTag::Null) => output.extend_from_slice(b"null"),
        Some(VmValTag::Bool) => {
            output.extend_from_slice(if value.as_bool().unwrap_or(false) {
                b"true"
            } else {
                b"false"
            });
        }
        Some(VmValTag::Int) => output.extend_from_slice(
            int_fmt::to_string_radix(value.as_int().unwrap_or_default(), 10)
                .unwrap_or_else(|| "0".to_owned())
                .as_bytes(),
        ),
        Some(VmValTag::Float) => output.extend_from_slice(
            float_fmt::to_string(value.as_float().unwrap_or(f64::NAN)).as_bytes(),
        ),
        Some(VmValTag::Obj) => format_object(value, output),
        None => output.extend_from_slice(b"undefined"),
    }
}

struct FormatActiveGuard {
    id: super::ObjId,
    entered: bool,
}

impl FormatActiveGuard {
    fn new(id: super::ObjId) -> Self {
        let entered = FORMAT_ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            if active.contains(&id) || active.len() >= 64 {
                false
            } else {
                active.push(id);
                true
            }
        });
        Self { id, entered }
    }
}

impl Drop for FormatActiveGuard {
    fn drop(&mut self) {
        if self.entered {
            FORMAT_ACTIVE.with(|active| {
                let mut active = active.borrow_mut();
                if active.last() == Some(&self.id) {
                    active.pop();
                } else if let Some(index) = active.iter().rposition(|id| *id == self.id) {
                    active.remove(index);
                }
            });
        }
    }
}

/// Reads an Error-subclass field, treating missing and nullish values as
/// absent like the JavaScript runtime's `??` fallback in `__tsp_str`.
fn format_error_field(object: &super::heap::VmObject, field: &str) -> Option<VmValue> {
    object
        .fields
        .iter()
        .find(|entry| entry.name == field)
        .map(|entry| entry.value)
        .filter(|value| !value.is_nullish())
}

fn format_object(value: VmValue, output: &mut Vec<u8>) {
    let Some(id) = value.as_obj() else {
        output.extend_from_slice(b"undefined");
        return;
    };
    let Some(object) = object_snapshot(value) else {
        output.extend_from_slice(b"undefined");
        return;
    };
    match object {
        HeapObject::String(string) => output.extend_from_slice(&string.bytes),
        HeapObject::Enum(enumeration) => {
            let meta = with_runtime(|runtime| runtime.enums.get(&enumeration.meta_id).cloned());
            if let Some(meta) = meta {
                output.extend_from_slice(meta.name.as_bytes());
                output.push(b'.');
                if let Some(name) = meta.variants.get(enumeration.variant as usize) {
                    output.extend_from_slice(name.as_bytes());
                }
            } else {
                output.extend_from_slice(b"Enum");
            }
            if !enumeration.payload.is_empty() {
                output.push(b'(');
                for (index, item) in enumeration.payload.iter().copied().enumerate() {
                    if index > 0 {
                        output.extend_from_slice(b", ");
                    }
                    format_value_into(item, output);
                }
                output.push(b')');
            }
        }
        HeapObject::Array(array) => {
            let active = FormatActiveGuard::new(id);
            if !active.entered {
                output.extend_from_slice(b"[Circular]");
                return;
            }
            output.push(b'[');
            for (index, item) in array.items.iter().copied().enumerate() {
                if index > 0 {
                    output.extend_from_slice(b", ");
                }
                format_value_into(item, output);
            }
            output.push(b']');
        }
        HeapObject::Tuple(tuple) => {
            let active = FormatActiveGuard::new(id);
            if !active.entered {
                output.extend_from_slice(b"[Circular]");
                return;
            }
            output.push(b'[');
            for (index, item) in tuple.items.iter().copied().enumerate() {
                if index > 0 {
                    output.extend_from_slice(b", ");
                }
                format_value_into(item, output);
            }
            output.push(b']');
        }
        HeapObject::Object(object) => {
            let active = FormatActiveGuard::new(id);
            if !active.entered {
                output.extend_from_slice(b"[Circular]");
                return;
            }
            if super::object::meta_is_error(object.meta_id) {
                // Error subclasses format like built-in errors: `name: message`.
                match format_error_field(&object, "name") {
                    Some(name) => format_value_into(name, output),
                    None => output.extend_from_slice(b"Error"),
                }
                output.extend_from_slice(b": ");
                if let Some(message) = format_error_field(&object, "message") {
                    format_value_into(message, output);
                }
                return;
            }
            if super::object::has_instance_method(value, "toString") {
                let result = super::object::call_method(value, "toString", &[]);
                let _root = RootGuard::new(result);
                format_value_into(result, output);
            } else {
                output.extend_from_slice(b"[object Object]");
            }
        }
        HeapObject::Error(error) => {
            format_value_into(error.name, output);
            output.extend_from_slice(b": ");
            format_value_into(error.message, output);
        }
        HeapObject::Class(class_value) => {
            let name = with_runtime(|runtime| {
                runtime
                    .classes
                    .get(&class_value.meta_id)
                    .map(|meta| meta.name.clone())
                    .unwrap_or_else(|| "Class".to_owned())
            });
            output.extend_from_slice(b"[class ");
            output.extend_from_slice(name.as_bytes());
            output.push(b']');
        }
        HeapObject::Builtin(builtin) => {
            output.extend_from_slice(builtin.name.as_bytes());
            if let Some(member) = builtin.member {
                output.push(b'.');
                output.extend_from_slice(member.as_bytes());
            }
        }
        HeapObject::Closure(_) | HeapObject::BoundMethod(_) | HeapObject::MethodGroup(_) => {
            output.extend_from_slice(b"[Function]")
        }
        HeapObject::Box(_) => output.extend_from_slice(b"[Box]"),
        HeapObject::Iterator(_) => output.extend_from_slice(b"[Iterator]"),
        HeapObject::Generator(_) => output.extend_from_slice(b"[Generator]"),
        HeapObject::AsyncGenerator(_) => output.extend_from_slice(b"[AsyncGenerator]"),
        HeapObject::AsyncTask(_) => output.extend_from_slice(b"[AsyncTask]"),
        HeapObject::Promise(_) => output.extend_from_slice(b"[Promise]"),
        HeapObject::Map(map) => {
            let active = FormatActiveGuard::new(id);
            if !active.entered {
                output.extend_from_slice(b"[Circular]");
                return;
            }
            output.extend_from_slice(b"Map(");
            let mut first = true;
            for entry in map.entries.iter().filter(|entry| entry.alive) {
                if !first {
                    output.extend_from_slice(b", ");
                }
                first = false;
                format_value_into(entry.key, output);
                output.extend_from_slice(b" => ");
                format_value_into(entry.value, output);
            }
            output.push(b')');
        }
        HeapObject::Set(set) => {
            let active = FormatActiveGuard::new(id);
            if !active.entered {
                output.extend_from_slice(b"[Circular]");
                return;
            }
            output.extend_from_slice(b"Set(");
            let mut first = true;
            for entry in set.entries.iter().filter(|entry| entry.alive) {
                if !first {
                    output.extend_from_slice(b", ");
                }
                first = false;
                format_value_into(entry.value, output);
            }
            output.push(b')');
        }
        HeapObject::Reaction(_) => output.extend_from_slice(b"[Reaction]"),
        HeapObject::Date(date) => {
            output.extend_from_slice(date::format_iso(date.milliseconds).as_bytes())
        }
        HeapObject::RegExp(_) => output.extend_from_slice(b"[RegExp]"),
        HeapObject::AbortController(_) => output.extend_from_slice(b"[AbortController]"),
        HeapObject::AbortSignal(_) => output.extend_from_slice(b"[AbortSignal]"),
        HeapObject::Timer(_) => output.extend_from_slice(b"[Timer]"),
        HeapObject::AbortListener(_) => output.extend_from_slice(b"[AbortListener]"),
        HeapObject::EffectControl(_) => output.extend_from_slice(b"[EffectControl]"),
    }
}

pub fn is_string(value: VmValue) -> bool {
    is_obj_kind(value, VmObjKind::String)
}

#[allow(dead_code)]
pub(crate) fn array_value(items: Vec<VmValue>) -> HeapObject {
    HeapObject::Array(VmArray {
        items,
        regexp_match: false,
        regexp_index: i64::MIN,
        regexp_input: VmValue::undefined(),
        regexp_groups: VmValue::undefined(),
        regexp_indices: VmValue::undefined(),
    })
}
