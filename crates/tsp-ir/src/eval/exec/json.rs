//! Adapts evaluator values to the runtime's shared JSON token codec.

use super::*;
use crate::eval::utf16::scalar_string;
use tsp_runtime::core::json::{self, *};

pub(super) fn json_stringify(value: &RuntimeValue, indent: usize) -> Result<String, &'static str> {
    let mut tokens = Vec::new();
    write_value(&mut tokens, value, 0)?;
    json::stringify(&tokens, indent)
        .map(scalar_string)
        .map_err(|error| error.message)
}

fn write_value(
    tokens: &mut Vec<u8>,
    value: &RuntimeValue,
    depth: usize,
) -> Result<(), &'static str> {
    if depth > 128 {
        return Err("maximum nesting depth exceeded");
    }
    match value {
        RuntimeValue::Int(value) => write_number(tokens, *value as f64),
        RuntimeValue::Float(value) => write_number(tokens, *value),
        RuntimeValue::String(text) => write_string(tokens, text),
        RuntimeValue::Bool(value) => tokens.push(if *value { TOKEN_TRUE } else { TOKEN_FALSE }),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            let items = items.borrow();
            write_count(tokens, TOKEN_ARRAY_START, items.len());
            for item in items.iter() {
                write_value(tokens, item, depth + 1)?;
            }
            tokens.push(TOKEN_ARRAY_END);
        }
        RuntimeValue::Object(handle) => {
            let object = handle.borrow();
            match &object.internal {
                InternalState::Map(map) => {
                    write_count(tokens, TOKEN_OBJECT_START, map.len());
                    for (key, stored) in map.iter() {
                        write_string(tokens, &key.stringify());
                        write_value(tokens, &stored, depth + 1)?;
                    }
                    tokens.push(TOKEN_OBJECT_END);
                }
                InternalState::Set(set) => {
                    write_count(tokens, TOKEN_ARRAY_START, set.len());
                    for item in set.iter() {
                        write_value(tokens, &item, depth + 1)?;
                    }
                    tokens.push(TOKEN_ARRAY_END);
                }
                _ => {
                    let mut fields: Vec<_> = object.fields.iter().collect();
                    fields.sort_unstable_by_key(|(name, _)| *name);
                    write_count(tokens, TOKEN_OBJECT_START, fields.len());
                    for (name, value) in fields {
                        write_string(tokens, name);
                        write_value(tokens, value, depth + 1)?;
                    }
                    tokens.push(TOKEN_OBJECT_END);
                }
            }
        }
        RuntimeValue::Enum {
            enum_id,
            variant,
            payload,
        } if *enum_id == JSON_VALUE_ENUM => match (*variant, payload.first()) {
            (0, _) => tokens.push(TOKEN_NULL),
            (1, Some(value @ RuntimeValue::Bool(_)))
            | (2, Some(value @ (RuntimeValue::Int(_) | RuntimeValue::Float(_))))
            | (3, Some(value @ RuntimeValue::String(_)))
            | (4, Some(value @ (RuntimeValue::Array(_) | RuntimeValue::Tuple(_))))
            | (5, Some(value @ RuntimeValue::Object(_))) => write_value(tokens, value, depth + 1)?,
            _ => return Err("invalid JsonValue payload"),
        },
        _ => tokens.push(TOKEN_NULL),
    }
    Ok(())
}

fn write_count(tokens: &mut Vec<u8>, token: u8, count: usize) {
    tokens.push(token);
    tokens.extend_from_slice(&(count as u32).to_le_bytes());
}

fn write_string(tokens: &mut Vec<u8>, text: &str) {
    write_count(tokens, TOKEN_STRING, text.len());
    tokens.extend_from_slice(text.as_bytes());
}

fn write_number(tokens: &mut Vec<u8>, number: f64) {
    tokens.push(TOKEN_NUMBER);
    tokens.extend_from_slice(&number.to_le_bytes());
}

pub(super) fn json_parse(text: &str) -> Result<RuntimeValue, JsonError> {
    let tokens = json::parse(text.as_bytes())?;
    Ok(read_value(&mut tokens.as_slice()))
}

// The shared parser is the only producer of this input. It validates grammar,
// nesting and token lengths before the evaluator reconstructs its value tree.
fn take<'a>(tokens: &mut &'a [u8], count: usize) -> &'a [u8] {
    let (head, tail) = tokens.split_at(count);
    *tokens = tail;
    head
}

fn read_count(tokens: &mut &[u8]) -> usize {
    u32::from_le_bytes(take(tokens, 4).try_into().expect("four token bytes")) as usize
}

fn read_string(tokens: &mut &[u8]) -> String {
    let count = read_count(tokens);
    scalar_string(take(tokens, count).to_vec())
}

fn read_value(tokens: &mut &[u8]) -> RuntimeValue {
    let (variant, payload) = match take(tokens, 1)[0] {
        TOKEN_NULL => (0, vec![]),
        token @ (TOKEN_FALSE | TOKEN_TRUE) => (1, vec![RuntimeValue::Bool(token == TOKEN_TRUE)]),
        TOKEN_NUMBER => {
            let number = f64::from_le_bytes(take(tokens, 8).try_into().expect("eight token bytes"));
            (2, vec![RuntimeValue::Float(number)])
        }
        TOKEN_STRING => (3, vec![RuntimeValue::String(read_string(tokens))]),
        TOKEN_ARRAY_START => {
            let items = (0..read_count(tokens))
                .map(|_| read_value(tokens))
                .collect();
            take(tokens, 1);
            (4, vec![RuntimeValue::array(items)])
        }
        TOKEN_OBJECT_START => {
            let mut fields = MapState::new();
            for _ in 0..read_count(tokens) {
                take(tokens, 1); // TOKEN_STRING
                let key = RuntimeValue::String(read_string(tokens));
                fields.insert(key, read_value(tokens));
            }
            take(tokens, 1);
            (
                5,
                vec![RuntimeValue::with_internal(
                    None,
                    InternalState::Map(fields),
                )],
            )
        }
        _ => unreachable!("invalid token from shared JSON parser"),
    };
    RuntimeValue::Enum {
        enum_id: JSON_VALUE_ENUM,
        variant,
        payload,
    }
}
