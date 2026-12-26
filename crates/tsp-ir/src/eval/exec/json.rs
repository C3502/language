//! JSON serialization for evaluator `Json.stringify` calls.

use super::*;

/// Serializes a runtime value to JSON with proper string escaping.
pub(super) fn json_stringify(value: &RuntimeValue) -> String {
    json_value(value, 0)
}

fn json_value(value: &RuntimeValue, depth: u32) -> String {
    if depth > 128 {
        return "null".to_string();
    }
    match value {
        RuntimeValue::Int(value) => value.to_string(),
        RuntimeValue::Float(value) => {
            if !value.is_finite() {
                "null".to_string()
            } else if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                format!("{}", *value as i64)
            } else {
                value.to_string()
            }
        }
        RuntimeValue::String(text) => json_string(text),
        RuntimeValue::Bool(value) => value.to_string(),
        RuntimeValue::Null | RuntimeValue::Undefined => "null".to_string(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            let items = items
                .borrow()
                .iter()
                .map(|item| json_value(item, depth + 1))
                .collect::<Vec<_>>()
                .join(",");
            format!("[{items}]")
        }
        RuntimeValue::Object(handle) => {
            if let InternalState::Map(map) = &handle.borrow().internal {
                let fields = map
                    .iter()
                    .map(|(key, stored)| {
                        format!(
                            "{}:{}",
                            json_string(&key.stringify()),
                            json_value(&stored, depth + 1)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                return format!("{{{fields}}}");
            }
            if let InternalState::Set(set) = &handle.borrow().internal {
                let items = set
                    .iter()
                    .map(|item| json_value(&item, depth + 1))
                    .collect::<Vec<_>>()
                    .join(",");
                return format!("[{items}]");
            }
            let mut fields: Vec<(String, RuntimeValue)> = handle
                .borrow()
                .fields
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            fields.sort_by(|left, right| left.0.cmp(&right.0));
            let fields = fields
                .into_iter()
                .map(|(name, field)| {
                    format!("{}:{}", json_string(&name), json_value(&field, depth + 1))
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{fields}}}")
        }
        RuntimeValue::Enum {
            enum_id,
            variant,
            payload,
        } if *enum_id == JSON_VALUE_ENUM => {
            let field = |index: usize| payload.get(index);
            match *variant {
                // JsonValue: Null, Boolean, Number, String, Array, Object
                0 => "null".to_string(),
                1 => field(0)
                    .map(|value| json_value(value, depth + 1))
                    .unwrap_or_else(|| "null".to_string()),
                2 => match field(0) {
                    Some(RuntimeValue::Float(value)) if !value.is_finite() => "null".to_string(),
                    Some(RuntimeValue::Int(value)) => value.to_string(),
                    Some(RuntimeValue::Float(value)) => {
                        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                            format!("{}", *value as i64)
                        } else {
                            value.to_string()
                        }
                    }
                    _ => "null".to_string(),
                },
                3 => match field(0) {
                    Some(RuntimeValue::String(text)) => json_string(text),
                    Some(other) => json_string(&other.stringify()),
                    None => "\"\"".to_string(),
                },
                4 => match field(0) {
                    Some(RuntimeValue::Array(items)) | Some(RuntimeValue::Tuple(items)) => {
                        let items = items
                            .borrow()
                            .iter()
                            .map(|item| json_value(item, depth + 1))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("[{items}]")
                    }
                    _ => "[]".to_string(),
                },
                5 => match field(0) {
                    Some(value @ RuntimeValue::Object(_)) => json_value(value, depth + 1),
                    _ => "{}".to_string(),
                },
                _ => "null".to_string(),
            }
        }
        RuntimeValue::Enum { .. } | RuntimeValue::Closure { .. } => "null".to_string(),
        RuntimeValue::PromiseResolved(_) | RuntimeValue::PromiseRejected(_) => "null".to_string(),
    }
}

fn json_string(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 2);
    escaped.push('"');
    for ch in text.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\u{08}' => escaped.push_str("\\b"),
            '\u{0c}' => escaped.push_str("\\f"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                escaped.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => escaped.push(ch),
        }
    }
    escaped.push('"');
    escaped
}
