//! Direct bridge between `core::json`'s token stream and safe VM values.

use super::abi::{VmObjKind, VmValue};
use super::collections;
use super::error::{raise, std_error_new, trap};
use super::heap::{HeapObject, RootGuard};
use super::object;
use super::primitive;

const JSON_VALUE_TYPE: u32 = 0xFFFF_FFE0;
const VARIANTS: &[&str] = &["Null", "Boolean", "Number", "String", "Array", "Object"];

fn json_enum(variant: u32, payload: &[VmValue]) -> VmValue {
    object::enum_new_owned("JsonValue", JSON_VALUE_TYPE, VARIANTS, variant, payload)
}

fn payload(value: &VmValue) -> VmValue {
    match object::object_snapshot(*value) {
        Some(HeapObject::Enum(enumeration)) => enumeration
            .payload
            .first()
            .copied()
            .unwrap_or_else(VmValue::undefined),
        _ => VmValue::undefined(),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> u8 {
        let Some(byte) = self.bytes.get(self.position).copied() else {
            trap("corrupt JSON token stream");
        };
        self.position += 1;
        byte
    }

    fn u32(&mut self) -> u32 {
        let end = self.position.saturating_add(4);
        let Some(bytes) = self.bytes.get(self.position..end) else {
            trap("corrupt JSON token stream");
        };
        self.position = end;
        u32::from_le_bytes(bytes.try_into().expect("four bytes"))
    }

    fn f64(&mut self) -> f64 {
        let end = self.position.saturating_add(8);
        let Some(bytes) = self.bytes.get(self.position..end) else {
            trap("corrupt JSON token stream");
        };
        self.position = end;
        f64::from_bits(u64::from_le_bytes(bytes.try_into().expect("eight bytes")))
    }

    fn string(&mut self) -> VmValue {
        let length = self.u32() as usize;
        let end = self.position.saturating_add(length);
        let Some(bytes) = self.bytes.get(self.position..end) else {
            trap("corrupt JSON token stream");
        };
        self.position = end;
        primitive::str_from_bytes(bytes)
    }
}

fn parse_value(reader: &mut Reader<'_>, depth: usize) -> VmValue {
    if depth > 1024 {
        raise(std_error_new("Error", "JSON nesting is too deep"));
        return VmValue::undefined();
    }
    match reader.byte() {
        crate::core::json::TOKEN_NULL => json_enum(0, &[]),
        crate::core::json::TOKEN_FALSE => json_enum(1, &[VmValue::bool(false)]),
        crate::core::json::TOKEN_TRUE => json_enum(1, &[VmValue::bool(true)]),
        crate::core::json::TOKEN_NUMBER => json_enum(2, &[VmValue::float(reader.f64())]),
        crate::core::json::TOKEN_STRING => {
            let value = reader.string();
            json_enum(3, &[value])
        }
        crate::core::json::TOKEN_ARRAY_START => {
            let count = reader.u32() as usize;
            let array = super::array::array_new(&[]);
            let _root = RootGuard::new(array);
            for _ in 0..count {
                let item = parse_value(reader, depth + 1);
                if super::error::error_pending() {
                    return VmValue::undefined();
                }
                let _item_root = RootGuard::new(item);
                super::array::array_push(array, &[item]);
            }
            if reader.byte() != crate::core::json::TOKEN_ARRAY_END {
                trap("corrupt JSON token stream");
            }
            json_enum(4, &[array])
        }
        crate::core::json::TOKEN_OBJECT_START => {
            let count = reader.u32() as usize;
            let map = collections::map_new(&[]);
            let _root = RootGuard::new(map);
            for _ in 0..count {
                if reader.byte() != crate::core::json::TOKEN_STRING {
                    trap("corrupt JSON token stream");
                }
                let key = reader.string();
                let _key_root = RootGuard::new(key);
                let value = parse_value(reader, depth + 1);
                if super::error::error_pending() {
                    return VmValue::undefined();
                }
                let _value_root = RootGuard::new(value);
                collections::map_method(map, "set", &[key, value]);
            }
            if reader.byte() != crate::core::json::TOKEN_OBJECT_END {
                trap("corrupt JSON token stream");
            }
            json_enum(5, &[map])
        }
        crate::core::json::TOKEN_ARRAY_END | crate::core::json::TOKEN_OBJECT_END => {
            trap("corrupt JSON token stream")
        }
        _ => trap("corrupt JSON token stream"),
    }
}

enum FlatTask {
    Visit(VmValue),
    ObjectKey(VmValue),
    End(ObjId),
}

use super::ObjId;

fn push_u32(tokens: &mut Vec<u8>, value: usize, message: &str) {
    let value = u32::try_from(value).unwrap_or_else(|_| trap(message));
    tokens.extend_from_slice(&value.to_le_bytes());
}

fn flatten(root: VmValue) -> Result<Vec<u8>, &'static str> {
    let _root = RootGuard::new(root);
    let mut tokens = Vec::new();
    let mut tasks = vec![FlatTask::Visit(root)];
    let mut active = Vec::<ObjId>::new();
    while let Some(task) = tasks.pop() {
        match task {
            FlatTask::End(id) => {
                if active.last().copied() == Some(id) {
                    active.pop();
                } else if let Some(index) = active.iter().rposition(|item| *item == id) {
                    active.remove(index);
                }
                let token = object::object_snapshot(VmValue::obj(id));
                if let Some(HeapObject::Enum(enumeration)) = token {
                    if enumeration.variant == 4 {
                        tokens.push(crate::core::json::TOKEN_ARRAY_END);
                    } else {
                        tokens.push(crate::core::json::TOKEN_OBJECT_END);
                    }
                }
                continue;
            }
            FlatTask::ObjectKey(key) => {
                let Some(bytes) = primitive::as_string_bytes(key) else {
                    return Err("JsonValue.Object keys must be Strings");
                };
                tokens.push(crate::core::json::TOKEN_STRING);
                push_u32(&mut tokens, bytes.len(), "JSON string is too large");
                tokens.extend_from_slice(&bytes);
            }
            FlatTask::Visit(value) => {
                let Some(HeapObject::Enum(enumeration)) = object::object_snapshot(value) else {
                    return Err("Json.stringify: value is not a JsonValue");
                };
                if enumeration.meta_id != JSON_VALUE_TYPE {
                    return Err("Json.stringify: value is not a JsonValue");
                }
                match enumeration.variant {
                    0 => tokens.push(crate::core::json::TOKEN_NULL),
                    1 => {
                        let value = payload(&value);
                        let Some(boolean) = value.as_bool() else {
                            return Err("JsonValue.Boolean expects a Boolean payload");
                        };
                        tokens.push(if boolean {
                            crate::core::json::TOKEN_TRUE
                        } else {
                            crate::core::json::TOKEN_FALSE
                        });
                    }
                    2 => {
                        let value = payload(&value);
                        let number = value
                            .as_float()
                            .or_else(|| value.as_int().map(|number| number as f64))
                            .unwrap_or(f64::NAN);
                        if !number.is_finite() {
                            return Err("Json.stringify: non-finite number");
                        }
                        tokens.push(crate::core::json::TOKEN_NUMBER);
                        tokens.extend_from_slice(&number.to_bits().to_le_bytes());
                    }
                    3 => {
                        let value = payload(&value);
                        let Some(bytes) = primitive::as_string_bytes(value) else {
                            return Err("JsonValue.String expects a String payload");
                        };
                        tokens.push(crate::core::json::TOKEN_STRING);
                        push_u32(&mut tokens, bytes.len(), "JSON string is too large");
                        tokens.extend_from_slice(&bytes);
                    }
                    4 | 5 => {
                        let container = payload(&value);
                        let expected = if enumeration.variant == 4 {
                            VmObjKind::Array
                        } else {
                            VmObjKind::Map
                        };
                        if !primitive::is_obj_kind(container, expected) {
                            return Err(if enumeration.variant == 4 {
                                "JsonValue.Array expects an Array payload"
                            } else {
                                "JsonValue.Object expects a Map payload"
                            });
                        }
                        let id = value.as_obj().expect("JsonValue handle");
                        if active.contains(&id) {
                            return Err("Json.stringify: cyclic structure");
                        }
                        active.push(id);
                        if enumeration.variant == 4 {
                            let items = super::array::items_snapshot(container);
                            tokens.push(crate::core::json::TOKEN_ARRAY_START);
                            push_u32(&mut tokens, items.len(), "JSON output is too large");
                            tasks.push(FlatTask::End(id));
                            for item in items.into_iter().rev() {
                                tasks.push(FlatTask::Visit(item));
                            }
                        } else {
                            let entries = collections::map_entries_for_json(container);
                            let live = entries.iter().filter(|entry| entry.alive).count();
                            tokens.push(crate::core::json::TOKEN_OBJECT_START);
                            push_u32(&mut tokens, live, "JSON output is too large");
                            tasks.push(FlatTask::End(id));
                            for entry in entries.into_iter().rev().filter(|entry| entry.alive) {
                                if !primitive::is_obj_kind(entry.key, VmObjKind::String) {
                                    return Err("JsonValue.Object keys must be Strings");
                                }
                                tasks.push(FlatTask::Visit(entry.value));
                                tasks.push(FlatTask::ObjectKey(entry.key));
                            }
                        }
                    }
                    _ => return Err("Json.stringify: value is not a JsonValue"),
                }
            }
        }
    }
    Ok(tokens)
}

pub fn json_parse(args: &[VmValue]) -> VmValue {
    let Some(text) = args.first().copied() else {
        raise(std_error_new("Error", "Json.parse expects a String"));
        return VmValue::undefined();
    };
    let Some(bytes) = primitive::as_string_bytes(text) else {
        raise(std_error_new("Error", "Json.parse expects a String"));
        return VmValue::undefined();
    };
    let tokens = match crate::core::json::parse(&bytes) {
        Ok(tokens) => tokens,
        Err(error) => {
            raise(std_error_new(
                "Error",
                &format!(
                    "Json.parse failed: {} at position {}",
                    error.message, error.position
                ),
            ));
            return VmValue::undefined();
        }
    };
    let mut reader = Reader {
        bytes: &tokens,
        position: 0,
    };
    let value = parse_value(&mut reader, 0);
    if super::error::error_pending() {
        return VmValue::undefined();
    }
    if reader.position != reader.bytes.len() {
        trap("corrupt JSON token stream");
    }
    value
}

pub fn json_stringify(args: &[VmValue]) -> VmValue {
    let value = args.first().copied().unwrap_or_else(VmValue::undefined);
    let indent = args
        .get(1)
        .and_then(|value| value.as_int())
        .unwrap_or(0)
        .clamp(0, 10) as usize;
    let _root = RootGuard::new(value);
    let tokens = match flatten(value) {
        Ok(tokens) => tokens,
        Err(message) => {
            raise(std_error_new("Error", message));
            return VmValue::undefined();
        }
    };
    match crate::core::json::stringify(&tokens, indent) {
        Ok(bytes) => primitive::str_from_bytes(&bytes),
        Err(error) => {
            raise(std_error_new("Error", error.message));
            VmValue::undefined()
        }
    }
}

pub fn json_value_construct(variant: &str, args: &[VmValue]) -> VmValue {
    let arg = args.first().copied().unwrap_or_else(VmValue::undefined);
    match variant {
        "Null" => json_enum(0, &[]),
        "Boolean" => json_enum(1, &[VmValue::bool(primitive::truthy(arg))]),
        "Number" => {
            let number = arg
                .as_float()
                .or_else(|| arg.as_int().map(|number| number as f64))
                .unwrap_or_else(|| trap("JsonValue.Number expects a Float payload"));
            json_enum(2, &[VmValue::float(number)])
        }
        "String" => json_enum(3, &[primitive::to_string(arg)]),
        "Array" => {
            if !primitive::is_obj_kind(arg, super::VmObjKind::Array) {
                trap("JsonValue.Array expects an Array payload");
            }
            json_enum(4, &[arg])
        }
        "Object" => {
            if !primitive::is_obj_kind(arg, super::VmObjKind::Map) {
                trap("JsonValue.Object expects a Map payload");
            }
            json_enum(5, &[arg])
        }
        _ => trap("unknown JsonValue variant"),
    }
}

pub fn call_json_builtin(name: &str, args: &[VmValue]) -> VmValue {
    if name == "Json.parse" {
        let value = json_parse(args);
        if super::error::error_pending() {
            return super::async_rt::promise_rejected(super::error::try_take().value);
        }
        return super::async_rt::promise_resolved(value);
    }
    if name == "Json.stringify" {
        let value = json_stringify(args);
        if super::error::error_pending() {
            return super::async_rt::promise_rejected(super::error::try_take().value);
        }
        return super::async_rt::promise_resolved(value);
    }
    if let Some(variant) = name.strip_prefix("JsonValue.") {
        return json_value_construct(variant, args);
    }
    trap(&format!("unknown standard library builtin: {name}"));
}
