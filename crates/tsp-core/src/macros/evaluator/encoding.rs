//! Macro evaluator: `std/encoding` (JsonValue, Json, Base64, TextEncoding).

use super::async_std::{error_value, settled_fulfilled, settled_rejected};
use super::stdlib::unsupported_static;
use super::*;
use std::cell::RefCell;
use std::rc::Rc;

const MAX_JSON_DEPTH: usize = 512;

fn enum_value(member: &str, fields: Vec<(String, MacroValue)>) -> MacroValue {
    MacroValue::EnumValue(Rc::new(MacroEnumValue {
        enum_name: "JsonValue".to_owned(),
        member: member.to_owned(),
        fields,
    }))
}

fn json_null_value() -> MacroValue {
    enum_value("Null", Vec::new())
}

fn json_boolean_value(value: bool) -> MacroValue {
    enum_value(
        "Boolean",
        vec![("value".to_owned(), MacroValue::Boolean(value))],
    )
}

fn json_number_value(value: f64) -> MacroValue {
    enum_value(
        "Number",
        vec![("value".to_owned(), MacroValue::Float(value))],
    )
}

fn json_string_value(value: MacroValue) -> MacroValue {
    enum_value("String", vec![("value".to_owned(), value)])
}

fn json_array_value(items: Vec<MacroValue>) -> MacroValue {
    enum_value(
        "Array",
        vec![("items".to_owned(), MacroValue::Array(items.into()))],
    )
}

fn json_object_value(entries: Vec<(MacroValue, MacroValue)>) -> MacroValue {
    enum_value(
        "Object",
        vec![(
            "entries".to_owned(),
            MacroValue::Map(Rc::new(RefCell::new(entries))),
        )],
    )
}

pub(in crate::macros) fn construct_json_value(
    span: Span,
    member: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    let payload = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
    match member {
        "Null" => Ok(json_null_value()),
        "Boolean" => Ok(enum_value("Boolean", vec![("value".to_owned(), payload)])),
        "Number" => Ok(enum_value("Number", vec![("value".to_owned(), payload)])),
        "String" => Ok(enum_value("String", vec![("value".to_owned(), payload)])),
        "Array" => Ok(enum_value("Array", vec![("items".to_owned(), payload)])),
        "Object" => Ok(enum_value("Object", vec![("entries".to_owned(), payload)])),
        other => Err(unsupported_static("JsonValue", other, span)),
    }
}

fn is_digit(unit: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&unit)
}

fn hex_digit(unit: u16) -> Option<u16> {
    match unit {
        unit if (b'0' as u16..=b'9' as u16).contains(&unit) => Some(unit - b'0' as u16),
        unit if (b'a' as u16..=b'f' as u16).contains(&unit) => Some(unit - b'a' as u16 + 10),
        unit if (b'A' as u16..=b'F' as u16).contains(&unit) => Some(unit - b'A' as u16 + 10),
        _ => None,
    }
}

struct JsonParser<'a> {
    units: &'a [u16],
    position: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn new(units: &'a [u16]) -> Self {
        Self {
            units,
            position: 0,
            depth: 0,
        }
    }

    fn parse_document(&mut self) -> Result<MacroValue, ()> {
        self.skip_whitespace();
        let value = self.parse_value()?;
        self.skip_whitespace();
        if self.position == self.units.len() {
            Ok(value)
        } else {
            Err(())
        }
    }

    fn peek(&self) -> Option<u16> {
        self.units.get(self.position).copied()
    }

    fn skip_whitespace(&mut self) {
        while let Some(unit) = self.peek() {
            if matches!(unit, 0x20 | 0x09 | 0x0A | 0x0D) {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), ()> {
        let expected: Vec<u16> = literal.encode_utf16().collect();
        let end = self.position + expected.len();
        if self.units.get(self.position..end) == Some(expected.as_slice()) {
            self.position = end;
            Ok(())
        } else {
            Err(())
        }
    }

    fn parse_value(&mut self) -> Result<MacroValue, ()> {
        match self.peek().ok_or(())? {
            unit if unit == b'{' as u16 => self.parse_object(),
            unit if unit == b'[' as u16 => self.parse_array(),
            unit if unit == b'"' as u16 => {
                let units = self.parse_string()?;
                Ok(json_string_value(MacroValue::from_utf16_string(
                    units.into_iter().collect(),
                )))
            }
            unit if unit == b't' as u16 => {
                self.expect_literal("true")?;
                Ok(json_boolean_value(true))
            }
            unit if unit == b'f' as u16 => {
                self.expect_literal("false")?;
                Ok(json_boolean_value(false))
            }
            unit if unit == b'n' as u16 => {
                self.expect_literal("null")?;
                Ok(json_null_value())
            }
            unit if unit == b'-' as u16 || is_digit(unit) => {
                Ok(json_number_value(self.parse_number()?))
            }
            _ => Err(()),
        }
    }

    fn parse_array(&mut self) -> Result<MacroValue, ()> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(());
        }
        self.position += 1;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']' as u16) {
            self.position += 1;
            return Ok(json_array_value(items));
        }
        loop {
            self.skip_whitespace();
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.peek() {
                Some(unit) if unit == b',' as u16 => self.position += 1,
                Some(unit) if unit == b']' as u16 => {
                    self.position += 1;
                    break;
                }
                _ => return Err(()),
            }
        }
        Ok(json_array_value(items))
    }

    fn parse_object(&mut self) -> Result<MacroValue, ()> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(());
        }
        self.position += 1;
        let mut entries: Vec<(MacroValue, MacroValue)> = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}' as u16) {
            self.position += 1;
            return Ok(json_object_value(entries));
        }
        loop {
            self.skip_whitespace();
            let key_units = self.parse_string()?;
            let key = MacroValue::from_utf16_string(key_units.into_iter().collect());
            self.skip_whitespace();
            if self.peek() != Some(b':' as u16) {
                return Err(());
            }
            self.position += 1;
            self.skip_whitespace();
            let value = self.parse_value()?;
            if let Some(existing) = entries
                .iter_mut()
                .find(|(candidate, _)| macro_values_equal(candidate, &key))
            {
                existing.1 = value;
            } else {
                entries.push((key, value));
            }
            self.skip_whitespace();
            match self.peek() {
                Some(unit) if unit == b',' as u16 => self.position += 1,
                Some(unit) if unit == b'}' as u16 => {
                    self.position += 1;
                    break;
                }
                _ => return Err(()),
            }
        }
        Ok(json_object_value(entries))
    }

    fn parse_string(&mut self) -> Result<Vec<u16>, ()> {
        if self.peek() != Some(b'"' as u16) {
            return Err(());
        }
        self.position += 1;
        let mut units = Vec::new();
        loop {
            let unit = self.peek().ok_or(())?;
            self.position += 1;
            if unit == b'"' as u16 {
                return Ok(units);
            }
            if unit == b'\\' as u16 {
                let escape = self.peek().ok_or(())?;
                self.position += 1;
                match escape {
                    value if value == b'"' as u16 => units.push(b'"' as u16),
                    value if value == b'\\' as u16 => units.push(b'\\' as u16),
                    value if value == b'/' as u16 => units.push(b'/' as u16),
                    value if value == b'b' as u16 => units.push(0x08),
                    value if value == b'f' as u16 => units.push(0x0C),
                    value if value == b'n' as u16 => units.push(0x0A),
                    value if value == b'r' as u16 => units.push(0x0D),
                    value if value == b't' as u16 => units.push(0x09),
                    value if value == b'u' as u16 => {
                        let mut decoded = 0u16;
                        for _ in 0..4 {
                            let digit = self.peek().ok_or(())?;
                            self.position += 1;
                            decoded = (decoded << 4) | hex_digit(digit).ok_or(())?;
                        }
                        units.push(decoded);
                    }
                    _ => return Err(()),
                }
                continue;
            }
            if unit < 0x20 {
                return Err(());
            }
            units.push(unit);
        }
    }

    fn parse_number(&mut self) -> Result<f64, ()> {
        let start = self.position;
        if self.peek() == Some(b'-' as u16) {
            self.position += 1;
        }
        match self.peek().ok_or(())? {
            unit if unit == b'0' as u16 => {
                self.position += 1;
                if matches!(self.peek(), Some(next) if is_digit(next)) {
                    return Err(());
                }
            }
            unit if (b'1' as u16..=b'9' as u16).contains(&unit) => {
                self.position += 1;
                while matches!(self.peek(), Some(next) if is_digit(next)) {
                    self.position += 1;
                }
            }
            _ => return Err(()),
        }
        if self.peek() == Some(b'.' as u16) {
            self.position += 1;
            if !matches!(self.peek(), Some(next) if is_digit(next)) {
                return Err(());
            }
            while matches!(self.peek(), Some(next) if is_digit(next)) {
                self.position += 1;
            }
        }
        if matches!(self.peek(), Some(unit) if unit == b'e' as u16 || unit == b'E' as u16) {
            self.position += 1;
            if matches!(self.peek(), Some(unit) if unit == b'+' as u16 || unit == b'-' as u16) {
                self.position += 1;
            }
            if !matches!(self.peek(), Some(next) if is_digit(next)) {
                return Err(());
            }
            while matches!(self.peek(), Some(next) if is_digit(next)) {
                self.position += 1;
            }
        }
        let text = String::from_utf16_lossy(&self.units[start..self.position]);
        text.parse::<f64>().map_err(|_| ())
    }
}

fn parse_json_document(units: &[u16]) -> Result<MacroValue, ()> {
    JsonParser::new(units).parse_document()
}

pub(in crate::macros) fn call_json_static(
    span: Span,
    name: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    match name {
        "parse" => {
            let Some(units) = arguments.first().and_then(|value| {
                value
                    .string_units()
                    .map(|units| units.collect::<Vec<u16>>())
            }) else {
                return Ok(settled_rejected(error_value(
                    "Json.parse requires a String",
                )));
            };
            match parse_json_document(&units) {
                Ok(value) => Ok(settled_fulfilled(value)),
                Err(()) => Ok(settled_rejected(error_value("invalid JSON"))),
            }
        }
        "stringify" => {
            let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            let indent = arguments.get(1).cloned().unwrap_or(MacroValue::Undefined);
            match stringify_json(&value, &indent) {
                Ok(text) => Ok(settled_fulfilled(MacroValue::String(text))),
                Err(message) => Ok(settled_rejected(error_value(message))),
            }
        }
        other => Err(unsupported_static("Json", other, span)),
    }
}

fn stringify_json(value: &MacroValue, indent: &MacroValue) -> Result<String, &'static str> {
    let width = match indent {
        MacroValue::Undefined => 0usize,
        MacroValue::Int(value) => (*value).clamp(0, 1024) as usize,
        MacroValue::UInt(value) => usize::try_from(*value).unwrap_or(1024).min(1024),
        _ => return Err("Json.stringify indent must be an Int"),
    };
    let mut stack = Vec::new();
    serialize_json(value, 0, width, &mut stack)
}

fn indent_text(width: usize, depth: usize) -> String {
    let count = width.saturating_mul(depth).min(1 << 20);
    " ".repeat(count)
}

fn serialize_json(
    current: &MacroValue,
    depth: usize,
    width: usize,
    stack: &mut Vec<usize>,
) -> Result<String, &'static str> {
    let MacroValue::EnumValue(enum_value) = current else {
        return Err("expected a JsonValue");
    };
    if enum_value.enum_name != "JsonValue" {
        return Err("expected a JsonValue");
    }
    let payload = enum_value.fields.first().map(|(_, value)| value);
    match enum_value.member.as_str() {
        "Null" => Ok("null".to_owned()),
        "Boolean" => match payload {
            Some(MacroValue::Boolean(value)) => Ok(if *value {
                "true".to_owned()
            } else {
                "false".to_owned()
            }),
            _ => Err("invalid JsonValue.Boolean payload"),
        },
        "Number" => match payload {
            Some(MacroValue::Float(value)) if value.is_finite() => Ok(ecmascript_number(*value)),
            Some(MacroValue::Int(value)) => Ok(ecmascript_number(*value as f64)),
            Some(MacroValue::UInt(value)) => Ok(ecmascript_number(*value as f64)),
            _ => Err("JSON cannot serialize non-finite numbers"),
        },
        "String" => match payload {
            Some(value @ (MacroValue::String(_) | MacroValue::UnpairedString(_))) => {
                let units = value
                    .string_units()
                    .map(|units| units.collect::<Vec<u16>>())
                    .unwrap_or_default();
                Ok(quote_json_string(&units))
            }
            _ => Err("invalid JsonValue.String payload"),
        },
        "Array" => {
            let Some(MacroValue::Array(items)) = payload else {
                return Err("invalid JsonValue.Array payload");
            };
            let id = items.id();
            if stack.contains(&id) {
                return Err("cyclic JsonValue cannot be serialized");
            }
            let snapshot = items.snapshot();
            if snapshot.is_empty() {
                return Ok("[]".to_owned());
            }
            stack.push(id);
            let mut parts = Vec::with_capacity(snapshot.len());
            for item in snapshot.iter() {
                parts.push(serialize_json(item, depth + 1, width, stack)?);
            }
            stack.pop();
            if width == 0 {
                Ok(format!("[{}]", parts.join(",")))
            } else {
                let child = indent_text(width, depth + 1);
                let close = indent_text(width, depth);
                Ok(format!(
                    "[\n{}{}\n{}]",
                    child,
                    parts.join(&format!(",\n{child}")),
                    close
                ))
            }
        }
        "Object" => {
            let Some(MacroValue::Map(entries)) = payload else {
                return Err("invalid JsonValue.Object payload");
            };
            let id = Rc::as_ptr(entries) as usize;
            if stack.contains(&id) {
                return Err("cyclic JsonValue cannot be serialized");
            }
            stack.push(id);
            let snapshot = entries.borrow().clone();
            let separator = if width == 0 { ":" } else { ": " };
            let mut parts = Vec::with_capacity(snapshot.len());
            for (key, value) in &snapshot {
                let Some(units) = key.string_units().map(|units| units.collect::<Vec<u16>>())
                else {
                    return Err("JSON object keys must be Strings");
                };
                let serialized = serialize_json(value, depth + 1, width, stack)?;
                parts.push(format!(
                    "{}{separator}{serialized}",
                    quote_json_string(&units)
                ));
            }
            stack.pop();
            if parts.is_empty() {
                Ok("{}".to_owned())
            } else if width == 0 {
                Ok(format!("{{{}}}", parts.join(",")))
            } else {
                let child = indent_text(width, depth + 1);
                let close = indent_text(width, depth);
                Ok(format!(
                    "{{\n{}{}\n{}}}",
                    child,
                    parts.join(&format!(",\n{child}")),
                    close
                ))
            }
        }
        _ => Err("expected a JsonValue"),
    }
}

fn quote_json_string(units: &[u16]) -> String {
    let mut output = String::new();
    output.push('"');
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        match unit {
            0x22 => output.push_str("\\\""),
            0x5C => output.push_str("\\\\"),
            0x08 => output.push_str("\\b"),
            0x0C => output.push_str("\\f"),
            0x0A => output.push_str("\\n"),
            0x0D => output.push_str("\\r"),
            0x09 => output.push_str("\\t"),
            0x00..=0x1F => output.push_str(&format!("\\u{unit:04x}")),
            0xD800..=0xDBFF => {
                let mut paired = false;
                if let Some(&low) = units.get(index + 1) {
                    if (0xDC00..=0xDFFF).contains(&low) {
                        let code =
                            0x10000 + (((unit as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                        if let Some(character) = char::from_u32(code) {
                            output.push(character);
                            index += 2;
                            paired = true;
                        }
                    }
                }
                if !paired {
                    output.push_str(&format!("\\u{unit:04x}"));
                } else {
                    continue;
                }
            }
            0xDC00..=0xDFFF => output.push_str(&format!("\\u{unit:04x}")),
            _ => {
                if let Some(character) = char::from_u32(u32::from(unit)) {
                    output.push(character);
                }
            }
        }
        index += 1;
    }
    output.push('"');
    output
}

fn ecmascript_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let negative = value < 0.0;
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa
        .chars()
        .filter(|character| *character != '.')
        .collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let k = digits.len() as i32;
    let n = exponent + 1;
    let mut result = String::new();
    if negative {
        result.push('-');
    }
    if k <= n && n <= 21 {
        result.push_str(digits);
        for _ in 0..(n - k) {
            result.push('0');
        }
    } else if 0 < n && n <= 21 {
        let split = n as usize;
        result.push_str(&digits[..split]);
        result.push('.');
        result.push_str(&digits[split..]);
    } else if -6 < n && n <= 0 {
        result.push_str("0.");
        for _ in 0..(-n) {
            result.push('0');
        }
        result.push_str(digits);
    } else {
        result.push_str(&digits[..1]);
        if digits.len() > 1 {
            result.push('.');
            result.push_str(&digits[1..]);
        }
        result.push('e');
        if n > 0 {
            result.push('+');
        }
        result.push_str(&(n - 1).to_string());
    }
    result
}

const STANDARD_BASE64_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE_BASE64_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn select_base64_table(
    span: Span,
    alphabet: Option<&MacroValue>,
) -> MacroResult<&'static [u8; 64]> {
    match alphabet {
        None | Some(MacroValue::Undefined) => Ok(STANDARD_BASE64_TABLE),
        Some(MacroValue::Int(0)) | Some(MacroValue::UInt(0)) => Ok(STANDARD_BASE64_TABLE),
        Some(MacroValue::Int(1)) | Some(MacroValue::UInt(1)) => Ok(URL_SAFE_BASE64_TABLE),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            "unknown Base64 alphabet",
        )),
    }
}

pub(in crate::macros) fn call_base64_static(
    evaluator: &mut Evaluator<'_, '_>,
    span: Span,
    name: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    match name {
        "encode" => {
            let table = select_base64_table(span, arguments.get(1))?;
            let bytes_value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            let items = evaluator.iterable_values(&bytes_value, span)?;
            let mut output = Vec::with_capacity(items.len().div_ceil(3) * 4);
            let mut accumulator: u32 = 0;
            let mut bits: u32 = 0;
            for item in items {
                let byte = match item {
                    MacroValue::Int(value) => {
                        if !(0..=255).contains(&value) {
                            return Err(MacroError::new(
                                span,
                                "macro-execution",
                                "Base64 byte is outside UInt8 range",
                            ));
                        }
                        value as u8
                    }
                    MacroValue::UInt(value) => {
                        if value > 255 {
                            return Err(MacroError::new(
                                span,
                                "macro-execution",
                                "Base64 byte is outside UInt8 range",
                            ));
                        }
                        value as u8
                    }
                    MacroValue::Float(value)
                        if value.is_finite()
                            && value.fract() == 0.0
                            && (0.0..=255.0).contains(&value) =>
                    {
                        value as u8
                    }
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Base64.encode requires UInt8 bytes",
                        ))
                    }
                };
                accumulator = (accumulator << 8) | u32::from(byte);
                bits += 8;
                while bits >= 6 {
                    bits -= 6;
                    output.push(table[((accumulator >> bits) & 63) as usize]);
                    accumulator &= (1 << bits) - 1;
                }
            }
            if bits > 0 {
                output.push(table[((accumulator << (6 - bits)) & 63) as usize]);
            }
            while output.len() % 4 != 0 {
                output.push(b'=');
            }
            Ok(MacroValue::String(
                String::from_utf8(output).unwrap_or_default(),
            ))
        }
        "decode" => {
            let Some(units) = arguments.first().and_then(|value| {
                value
                    .string_units()
                    .map(|units| units.collect::<Vec<u16>>())
            }) else {
                return Ok(settled_rejected(error_value(
                    "Base64.decode requires a String",
                )));
            };
            let table = select_base64_table(span, arguments.get(1))?;
            match decode_base64_units(&units, table) {
                Ok(bytes) => Ok(settled_fulfilled(MacroValue::Array(
                    bytes
                        .into_iter()
                        .map(|byte| MacroValue::Int(i64::from(byte)))
                        .collect(),
                ))),
                Err(message) => Ok(settled_rejected(error_value(message))),
            }
        }
        other => Err(unsupported_static("Base64", other, span)),
    }
}

fn decode_base64_units(units: &[u16], table: &[u8; 64]) -> Result<Vec<u8>, &'static str> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    if !units.len().is_multiple_of(4) {
        return Err("invalid Base64 length");
    }
    let mut padding = 0usize;
    let mut end = units.len();
    while end > 0 && units[end - 1] == b'=' as u16 {
        padding += 1;
        end -= 1;
    }
    if padding > 2 {
        return Err("invalid Base64 padding");
    }
    for unit in &units[..end] {
        if *unit == b'=' as u16 {
            return Err("invalid Base64 padding");
        }
    }
    if padding == 0 {
        if !end.is_multiple_of(4) {
            return Err("invalid Base64 padding");
        }
    } else if end % 4 != 4 - padding {
        return Err("invalid Base64 padding");
    }
    let mut values = Vec::with_capacity(end);
    for unit in &units[..end] {
        let Some(value) = table
            .iter()
            .position(|candidate| u16::from(*candidate) == *unit)
        else {
            return Err("invalid Base64 character");
        };
        values.push(value as u32);
    }
    if let Some(&last) = values.last() {
        if padding == 2 && (last & 15) != 0 {
            return Err("invalid Base64 padding bits");
        }
        if padding == 1 && (last & 3) != 0 {
            return Err("invalid Base64 padding bits");
        }
    }
    let mut bytes = Vec::new();
    let mut index = 0;
    while index < values.len() {
        let first = values[index];
        let second = values.get(index + 1).copied().unwrap_or(0);
        let third = values.get(index + 2).copied().unwrap_or(0);
        let fourth = values.get(index + 3).copied().unwrap_or(0);
        bytes.push(((first << 2) | (second >> 4)) as u8);
        if index + 2 < values.len() {
            bytes.push((((second & 15) << 4) | (third >> 2)) as u8);
        }
        if index + 3 < values.len() {
            bytes.push((((third & 3) << 6) | fourth) as u8);
        }
        index += 4;
    }
    Ok(bytes)
}

fn is_utf8_encoding(value: Option<&MacroValue>) -> bool {
    matches!(
        value,
        None | Some(MacroValue::Undefined) | Some(MacroValue::Int(0)) | Some(MacroValue::UInt(0))
    )
}

pub(in crate::macros) fn call_text_encoding_static(
    evaluator: &mut Evaluator<'_, '_>,
    span: Span,
    name: &str,
    arguments: &[MacroValue],
) -> MacroResult<MacroValue> {
    match name {
        "encode" => {
            if !is_utf8_encoding(arguments.get(1)) {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "unknown text encoding",
                ));
            }
            let Some(units) = arguments.first().and_then(|value| {
                value
                    .string_units()
                    .map(|units| units.collect::<Vec<u16>>())
            }) else {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "TextEncoding.encode requires a String",
                ));
            };
            let text = String::from_utf16_lossy(&units);
            Ok(MacroValue::Array(
                text.into_bytes()
                    .into_iter()
                    .map(|byte| MacroValue::Int(i64::from(byte)))
                    .collect(),
            ))
        }
        "decode" => {
            if !is_utf8_encoding(arguments.get(1)) {
                return Ok(settled_rejected(error_value("unknown text encoding")));
            }
            let bytes_value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            let items = match evaluator.iterable_values(&bytes_value, span) {
                Ok(items) => items,
                Err(error) => return Ok(settled_rejected(error_value(error.message))),
            };
            let mut bytes = Vec::with_capacity(items.len());
            for item in items {
                let byte = match item {
                    MacroValue::Int(value) => {
                        if !(0..=255).contains(&value) {
                            return Ok(settled_rejected(error_value(
                                "byte is outside UInt8 range",
                            )));
                        }
                        value as u8
                    }
                    MacroValue::UInt(value) => {
                        if value > 255 {
                            return Ok(settled_rejected(error_value(
                                "byte is outside UInt8 range",
                            )));
                        }
                        value as u8
                    }
                    _ => {
                        return Ok(settled_rejected(error_value(
                            "TextEncoding.decode requires UInt8 bytes",
                        )))
                    }
                };
                bytes.push(byte);
            }
            match String::from_utf8(bytes) {
                Ok(text) => Ok(settled_fulfilled(MacroValue::String(text))),
                Err(_) => Ok(settled_rejected(error_value("invalid UTF-8"))),
            }
        }
        other => Err(unsupported_static("TextEncoding", other, span)),
    }
}
