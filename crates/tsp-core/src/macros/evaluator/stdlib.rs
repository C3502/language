//! Macro evaluator: standard library values and methods.

use super::super::regex::{self, MacroRegExp, MacroRegExpMatch};
use super::*;

#[derive(Clone, Copy)]
enum IntClass {
    Signed(i64, i64),
    Unsigned(u64),
}

fn int_class(class: &str) -> Option<IntClass> {
    Some(match class {
        "Int" | "Int.Int64" => IntClass::Signed(i64::MIN, i64::MAX),
        "Int.Int8" => IntClass::Signed(i8::MIN as i64, i8::MAX as i64),
        "Int.Int16" => IntClass::Signed(i16::MIN as i64, i16::MAX as i64),
        "Int.Int32" => IntClass::Signed(i32::MIN as i64, i32::MAX as i64),
        "Int.UInt8" => IntClass::Unsigned(u8::MAX as u64),
        "Int.UInt16" => IntClass::Unsigned(u16::MAX as u64),
        "Int.UInt32" => IntClass::Unsigned(u32::MAX as u64),
        "Int.UInt64" | "UInt" => IntClass::Unsigned(u64::MAX),
        _ => return None,
    })
}

fn is_float32_class(class: &str) -> bool {
    class == "Float.Float32"
}

fn ecmascript_whitespace(unit: u16) -> bool {
    matches!(
        unit,
        0x0009 | 0x000A | 0x000B | 0x000C | 0x000D | 0x0020 | 0x00A0 | 0x1680 | 0x2000
            ..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

fn is_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

fn is_well_formed(units: &[u16]) -> bool {
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if is_high_surrogate(unit) {
            if index + 1 < units.len() && is_low_surrogate(units[index + 1]) {
                index += 2;
                continue;
            }
            return false;
        }
        if is_low_surrogate(unit) {
            return false;
        }
        index += 1;
    }
    true
}

fn to_well_formed(units: &[u16]) -> Vec<u16> {
    let mut result = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if is_high_surrogate(unit) {
            if index + 1 < units.len() && is_low_surrogate(units[index + 1]) {
                result.push(unit);
                result.push(units[index + 1]);
                index += 2;
                continue;
            }
            result.push(0xFFFD);
        } else if is_low_surrogate(unit) {
            result.push(0xFFFD);
        } else {
            result.push(unit);
        }
        index += 1;
    }
    result
}

fn string_value(units: Vec<u16>) -> MacroValue {
    MacroValue::from_utf16_string(units.into_iter().collect())
}

fn units_from_string_value(value: &MacroValue, span: Span, context: &str) -> MacroResult<Vec<u16>> {
    value
        .string_units()
        .map(|units| units.collect())
        .ok_or_else(|| {
            MacroError::new(
                span,
                "macro-argument-type",
                format!(
                    "{context} expects a String, got {}",
                    value.type_description()
                ),
            )
        })
}

fn string_argument(
    arguments: &[MacroValue],
    index: usize,
    span: Span,
    _method: &str,
) -> MacroResult<Vec<u16>> {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => Ok(Vec::new()),
        Some(value) => Ok(macro_value_to_string(value, span)?.units().to_vec()),
    }
}

fn string_argument_or(
    arguments: &[MacroValue],
    index: usize,
    default: &str,
    span: Span,
    _method: &str,
) -> MacroResult<Vec<u16>> {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => Ok(default.encode_utf16().collect()),
        Some(value) => Ok(macro_value_to_string(value, span)?.units().to_vec()),
    }
}

fn integer_argument(arguments: &[MacroValue], index: usize, default: i64) -> i64 {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => default,
        Some(value) => match macro_number(value) {
            Some(number) if number.is_nan() => 0,
            Some(number) if number == f64::INFINITY => i64::MAX,
            Some(number) if number == f64::NEG_INFINITY => i64::MIN,
            Some(number) => number.trunc() as i64,
            None => 0,
        },
    }
}

fn clamp_index(value: i64, len: usize) -> usize {
    value.clamp(0, len as i64) as usize
}

fn relative_index(value: i64, len: usize) -> usize {
    let len_i = len as i64;
    if value < 0 {
        (len_i + value).max(0) as usize
    } else {
        value.min(len_i) as usize
    }
}

fn find_subsequence(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(haystack.len()));
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let start = from.min(haystack.len());
    if start + needle.len() > haystack.len() {
        return None;
    }
    (start..=haystack.len() - needle.len())
        .find(|&index| &haystack[index..index + needle.len()] == needle)
}

fn rfind_subsequence(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(haystack.len()));
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let max_start = from.min(haystack.len() - needle.len());
    (0..=max_start)
        .rev()
        .find(|&index| &haystack[index..index + needle.len()] == needle)
}

fn map_case(units: &[u16], upper: bool) -> Vec<u16> {
    match String::from_utf16(units) {
        Ok(text) => {
            let mapped = if upper {
                text.to_uppercase()
            } else {
                text.to_lowercase()
            };
            mapped.encode_utf16().collect()
        }
        Err(_) => units.to_vec(),
    }
}

fn signed_to_string_radix(value: i64, radix: u32) -> String {
    if radix == 10 {
        return value.to_string();
    }
    let negative = value < 0;
    let mut remaining = value.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = (remaining % u64::from(radix)) as u32;
        digits.push(char::from_digit(digit, radix).unwrap());
        remaining /= u64::from(radix);
        if remaining == 0 {
            break;
        }
    }
    if negative {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

fn unsigned_to_string_radix(value: u64, radix: u32) -> String {
    if radix == 10 {
        return value.to_string();
    }
    let mut remaining = value;
    let mut digits = Vec::new();
    loop {
        let digit = (remaining % u64::from(radix)) as u32;
        digits.push(char::from_digit(digit, radix).unwrap());
        remaining /= u64::from(radix);
        if remaining == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

fn parse_int_text(text: &str, radix: u32, class: IntClass, span: Span) -> MacroResult<MacroValue> {
    let out_of_range = || {
        MacroError::new(
            span,
            "macro-execution",
            "Int.parse result is out of range for the target Int type",
        )
    };
    let mut chars = text.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() || ch == '\u{FEFF}' {
            chars.next();
        } else {
            break;
        }
    }
    let mut negative = false;
    match chars.peek().copied() {
        Some('+') => {
            chars.next();
        }
        Some('-') => {
            negative = true;
            chars.next();
        }
        _ => {}
    }
    if radix == 16 && chars.peek() == Some(&'0') {
        let mut probe = chars.clone();
        probe.next();
        if matches!(probe.peek().copied(), Some('x' | 'X')) {
            probe.next();
            chars = probe;
        }
    }
    let mut value: u128 = 0;
    let mut digits = 0usize;
    for ch in chars {
        let Some(digit) = ch.to_digit(radix) else {
            break;
        };
        value = value
            .checked_mul(u128::from(radix))
            .and_then(|value| value.checked_add(u128::from(digit)))
            .ok_or_else(out_of_range)?;
        if value > u128::from(u64::MAX) + 1 {
            return Err(out_of_range());
        }
        digits += 1;
    }
    if digits == 0 {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "Int.parse found no digits",
        ));
    }
    match class {
        IntClass::Signed(min, max) => {
            let signed = if negative {
                if value > i64::MAX as u128 + 1 {
                    return Err(out_of_range());
                }
                if value == i64::MAX as u128 + 1 {
                    i64::MIN
                } else {
                    -(value as i64)
                }
            } else {
                if value > i128::from(i64::MAX) as u128 {
                    return Err(out_of_range());
                }
                value as i64
            };
            if signed < min || signed > max {
                return Err(out_of_range());
            }
            Ok(MacroValue::Int(signed))
        }
        IntClass::Unsigned(max) => {
            if negative && value != 0 {
                return Err(out_of_range());
            }
            if value > u128::from(max) {
                return Err(out_of_range());
            }
            Ok(MacroValue::UInt(value as u64))
        }
    }
}

fn parse_float_prefix(text: &str) -> Option<f64> {
    let trimmed = text.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{FEFF}');
    if trimmed.is_empty() {
        return None;
    }
    let (sign, rest) = match trimmed.as_bytes().first() {
        Some(b'+') => (1.0, &trimmed[1..]),
        Some(b'-') => (-1.0, &trimmed[1..]),
        _ => (1.0, trimmed),
    };
    if rest.starts_with("Infinity") {
        return Some(sign * f64::INFINITY);
    }
    if rest.starts_with("NaN") {
        return Some(f64::NAN);
    }
    let first = rest.chars().next()?;
    if !(first.is_ascii_digit() || first == '.') {
        return None;
    }
    for end in (1..=trimmed.len()).rev() {
        if !trimmed.is_char_boundary(end) {
            continue;
        }
        if let Ok(value) = trimmed[..end].parse::<f64>() {
            return Some(value);
        }
    }
    None
}

fn round_decimal_scaled(abs: f64, decimals: i32) -> f64 {
    let factor = 10f64.powi(decimals);
    let scaled = abs * factor;
    if !scaled.is_finite() {
        return abs;
    }
    (scaled + 0.5).floor() / factor
}

fn format_to_fixed(value: f64, digits: usize) -> String {
    if !value.is_finite() || value.abs() >= 1e21 {
        return format_number(value);
    }
    let negative = value < 0.0;
    let rounded = round_decimal_scaled(value.abs(), digits as i32);
    let sign = if negative && rounded != 0.0 { "-" } else { "" };
    format!("{sign}{:.*}", digits, rounded)
}

fn format_exponential(value: f64, digits: Option<usize>) -> String {
    if !value.is_finite() {
        return format_number(value);
    }
    let negative = value < 0.0;
    let sign = if negative { "-" } else { "" };
    let abs = value.abs();
    if abs == 0.0 {
        return match digits {
            Some(digits) => format!("{sign}{:.*}e+0", digits, 0.0),
            None => format!("{sign}0e+0"),
        };
    }
    match digits {
        Some(digits) => {
            let mut exponent = abs.log10().floor() as i32;
            let mut mantissa = round_decimal_scaled(abs / 10f64.powi(exponent), digits as i32);
            if mantissa >= 10.0 {
                mantissa /= 10.0;
                exponent += 1;
            }
            let exponent_sign = if exponent >= 0 { "+" } else { "-" };
            format!(
                "{sign}{:.*}e{exponent_sign}{}",
                digits,
                mantissa,
                exponent.abs()
            )
        }
        None => {
            let raw = format!("{abs:e}");
            let (mantissa, exponent) = raw.split_once('e').unwrap_or((&raw, "0"));
            let exponent: i32 = exponent.parse().unwrap_or(0);
            let exponent_sign = if exponent >= 0 { "+" } else { "-" };
            format!("{sign}{mantissa}e{exponent_sign}{}", exponent.abs())
        }
    }
}

fn format_precision(value: f64, precision: usize) -> String {
    if !value.is_finite() {
        return format_number(value);
    }
    let negative = value < 0.0;
    let sign = if negative { "-" } else { "" };
    let abs = value.abs();
    if abs == 0.0 {
        return format!("{sign}{:.*}", precision - 1, 0.0);
    }
    let mut exponent = abs.log10().floor() as i32;
    if exponent < -6 || exponent >= precision as i32 {
        let mut mantissa = round_decimal_scaled(abs / 10f64.powi(exponent), (precision - 1) as i32);
        if mantissa >= 10.0 {
            mantissa /= 10.0;
            exponent += 1;
        }
        let exponent_sign = if exponent >= 0 { "+" } else { "-" };
        return format!(
            "{sign}{:.*}e{exponent_sign}{}",
            precision - 1,
            mantissa,
            exponent.abs()
        );
    }
    let mut decimals = (precision as i32 - 1 - exponent).max(0) as usize;
    let rounded = round_decimal_scaled(abs, decimals as i32);
    if rounded >= 10f64.powi(exponent + 1) {
        exponent += 1;
        if exponent >= precision as i32 {
            let mantissa = round_decimal_scaled(abs / 10f64.powi(exponent), (precision - 1) as i32);
            let exponent_sign = if exponent >= 0 { "+" } else { "-" };
            return format!(
                "{sign}{:.*}e{exponent_sign}{}",
                precision - 1,
                mantissa,
                exponent.abs()
            );
        }
        decimals = (precision as i32 - 1 - exponent).max(0) as usize;
    }
    format!("{sign}{:.*}", decimals, rounded)
}

fn fraction_digits_argument(
    arguments: &[MacroValue],
    index: usize,
    default: usize,
    min: usize,
    max: usize,
    span: Span,
    method: &str,
) -> MacroResult<usize> {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => Ok(default),
        Some(value) => {
            let number = macro_number(value).unwrap_or(f64::NAN);
            let digits = if number.is_nan() { 0.0 } else { number.trunc() };
            if !digits.is_finite() || digits < min as f64 || digits > max as f64 {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("Float.{method} requires an integer between {min} and {max}"),
                ));
            }
            Ok(digits as usize)
        }
    }
}

fn optional_fraction_digits(
    arguments: &[MacroValue],
    index: usize,
    max: usize,
    span: Span,
    method: &str,
) -> MacroResult<Option<usize>> {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => Ok(None),
        Some(_) => fraction_digits_argument(arguments, index, 0, 0, max, span, method).map(Some),
    }
}

pub(super) fn unsupported_static(class: &str, name: &str, span: Span) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!("`{class}.{name}` is not supported in macro execution"),
    )
}

pub(super) fn unsupported_method(class: &str, name: &str, span: Span) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!("{class} does not support method `{name}` in macro execution"),
    )
}

fn regex_argument(
    arguments: &[MacroValue],
    index: usize,
    span: Span,
    method: &str,
) -> MacroResult<std::rc::Rc<std::cell::RefCell<MacroRegExp>>> {
    match arguments.get(index) {
        Some(MacroValue::RegExp(regex)) => Ok(regex.clone()),
        Some(other) => Err(MacroError::new(
            span,
            "macro-argument-type",
            format!(
                "String.{method} expects a RegExp, got {}",
                other.type_description()
            ),
        )),
        None => Err(MacroError::new(
            span,
            "macro-argument-type",
            format!("String.{method} requires a RegExp argument"),
        )),
    }
}

fn utf16_argument(arguments: &[MacroValue], index: usize, span: Span) -> MacroResult<Utf16String> {
    match arguments.get(index) {
        None | Some(MacroValue::Undefined) => Ok(Utf16String::default()),
        Some(value) => match value.string_units() {
            Some(units) => Ok(units.collect()),
            None => macro_value_to_string(value, span),
        },
    }
}

fn capture_slice<'a>(
    found: &MacroRegExpMatch,
    input: &'a [u16],
    index: usize,
) -> Option<&'a [u16]> {
    found
        .captures
        .get(index)
        .and_then(|capture| *capture)
        .map(|(start, end)| &input[start..end])
}

fn match_capture_value(found: &MacroRegExpMatch, index: usize) -> MacroValue {
    match found.captures.get(index).and_then(|capture| *capture) {
        Some((start, end)) => {
            MacroValue::from_utf16_string(found.input.units()[start..end].iter().copied().collect())
        }
        None => MacroValue::Undefined,
    }
}

fn expand_replacement(replacement: &[u16], found: &MacroRegExpMatch, input: &[u16]) -> Vec<u16> {
    let (match_start, match_end) = found
        .captures
        .first()
        .and_then(|capture| *capture)
        .unwrap_or((0, 0));
    let mut result = Vec::new();
    let mut index = 0;
    while index < replacement.len() {
        let unit = replacement[index];
        if unit != u16::from(b'$') {
            result.push(unit);
            index += 1;
            continue;
        }
        let Some(&next) = replacement.get(index + 1) else {
            result.push(unit);
            break;
        };
        if next > 0x7F {
            result.push(unit);
            index += 1;
            continue;
        }
        match next as u8 {
            b'$' => {
                result.push(u16::from(b'$'));
                index += 2;
            }
            b'&' => {
                result.extend_from_slice(&input[match_start..match_end]);
                index += 2;
            }
            b'`' => {
                result.extend_from_slice(&input[..match_start]);
                index += 2;
            }
            b'\'' => {
                result.extend_from_slice(&input[match_end..]);
                index += 2;
            }
            b'<' => {
                if let Some(close) =
                    (index + 2..replacement.len()).find(|&at| replacement[at] == u16::from(b'>'))
                {
                    let name = String::from_utf16_lossy(&replacement[index + 2..close]);
                    if let Some((_, group)) = found.named.iter().find(|(named, _)| named == &name) {
                        if let Some(units) = capture_slice(found, input, *group) {
                            result.extend_from_slice(units);
                        }
                    } else if found.named.is_empty() {
                        result.extend_from_slice(&replacement[index..=close]);
                    }
                    index = close + 1;
                } else {
                    result.push(unit);
                    index += 1;
                }
            }
            b'0'..=b'9' => {
                let first = (next as u8 - b'0') as usize;
                let mut group = first;
                let mut consumed = 2;
                if let Some(&second) = replacement.get(index + 2) {
                    if (u16::from(b'0')..=u16::from(b'9')).contains(&second) {
                        let two = first * 10 + (second as u8 - b'0') as usize;
                        if two < found.captures.len() {
                            group = two;
                            consumed = 3;
                        }
                    }
                }
                if group > 0 && group < found.captures.len() {
                    if let Some(units) = capture_slice(found, input, group) {
                        result.extend_from_slice(units);
                    }
                    index += consumed;
                } else {
                    result.push(unit);
                    index += 1;
                }
            }
            _ => {
                result.push(unit);
                index += 1;
            }
        }
    }
    result
}

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn call_prelude_static(
        &mut self,
        span: Span,
        class: &str,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if let Some(class_kind) = int_class(class) {
            return self.call_int_static(span, class, class_kind, name, arguments);
        }
        if class == "Float" || class == "Float.Float32" {
            return self.call_float_static(span, class, name, arguments);
        }
        match class {
            "String" => self.call_string_static(span, name, arguments),
            "RegExp" => match name {
                "parse" => self.construct_regexp(span, arguments),
                "escape" => {
                    let text = match arguments.first() {
                        Some(value) => macro_value_to_utf8_lossy(value, span)?,
                        None => String::new(),
                    };
                    Ok(MacroValue::String(regex::escape(&text)))
                }
                _ => Err(unsupported_static(class, name, span)),
            },
            "Console" => match name {
                "info" | "warn" | "error" => {
                    let mut parts = Vec::new();
                    for value in &arguments {
                        match macro_value_to_utf8_lossy(value, span) {
                            Ok(text) => parts.push(text),
                            Err(_) => parts.push(value.type_description().to_owned()),
                        }
                    }
                    // Never touch stdout: the language server speaks JSON-RPC there.
                    eprintln!("{}", parts.join(" "));
                    Ok(MacroValue::Undefined)
                }
                _ => Err(unsupported_static(class, name, span)),
            },
            "Process" => match name {
                "getCurrentProcess" => Ok(MacroValue::Process),
                _ => Err(unsupported_static(class, name, span)),
            },
            _ => Err(unsupported_static(class, name, span)),
        }
    }

    fn call_int_static(
        &self,
        span: Span,
        class: &str,
        class_kind: IntClass,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getMinValue" => Ok(match class_kind {
                IntClass::Signed(min, _) => MacroValue::Int(min),
                IntClass::Unsigned(_) => MacroValue::UInt(0),
            }),
            "getMaxValue" => Ok(match class_kind {
                IntClass::Signed(_, max) => MacroValue::Int(max),
                IntClass::Unsigned(max) => MacroValue::UInt(max),
            }),
            "parse" => {
                let text = match arguments.first() {
                    Some(value) => macro_value_to_utf8_lossy(value, span)?,
                    None => String::new(),
                };
                let radix = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => 10,
                    Some(value) => match macro_number(value) {
                        Some(number) if number.is_finite() => number.trunc() as i64,
                        _ => -1,
                    },
                };
                if !(2..=36).contains(&radix) {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Int.parse radix must be between 2 and 36",
                    ));
                }
                parse_int_text(&text, radix as u32, class_kind, span)
            }
            _ => Err(unsupported_static(class, name, span)),
        }
    }

    fn call_float_static(
        &self,
        span: Span,
        class: &str,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let float32 = is_float32_class(class);
        match name {
            "getEpsilon" => Ok(MacroValue::Float(if float32 {
                f32::EPSILON as f64
            } else {
                f64::EPSILON
            })),
            "getMinValue" => Ok(MacroValue::Float(if float32 {
                f32::from_bits(1) as f64
            } else {
                f64::from_bits(1)
            })),
            "getMaxValue" => Ok(MacroValue::Float(if float32 {
                f32::MAX as f64
            } else {
                f64::MAX
            })),
            "getNaN" => Ok(MacroValue::Float(f64::NAN)),
            "getPositiveInfinity" => Ok(MacroValue::Float(f64::INFINITY)),
            "getNegativeInfinity" => Ok(MacroValue::Float(f64::NEG_INFINITY)),
            "parse" => {
                let text = match arguments.first() {
                    Some(value) => macro_value_to_utf8_lossy(value, span)?,
                    None => String::new(),
                };
                let Some(value) = parse_float_prefix(&text) else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Float.parse could not parse {text:?}"),
                    ));
                };
                Ok(MacroValue::Float(value))
            }
            _ => Err(unsupported_static(class, name, span)),
        }
    }

    fn call_string_static(
        &self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "fromCharCode" => {
                let mut units = Vec::with_capacity(arguments.len());
                for value in &arguments {
                    let number = macro_number(value).unwrap_or(f64::NAN);
                    let unit = if number.is_nan() { 0.0 } else { number.trunc() };
                    units.push(unit.rem_euclid(65536.0) as u16);
                }
                Ok(string_value(units))
            }
            "fromCodePoint" => {
                let mut units = Vec::new();
                for value in &arguments {
                    let number = macro_number(value).unwrap_or(f64::NAN);
                    let code = if number.is_nan() { 0.0 } else { number.trunc() };
                    if number.is_infinite() || !(0.0..=1_114_111.0).contains(&code) {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "String.fromCodePoint requires code points between 0 and 0x10FFFF",
                        ));
                    }
                    let code = code as u32;
                    if code <= 0xFFFF {
                        units.push(code as u16);
                    } else {
                        let offset = code - 0x10000;
                        units.push((0xD800 + (offset >> 10)) as u16);
                        units.push((0xDC00 + (offset & 0x3FF)) as u16);
                    }
                }
                Ok(string_value(units))
            }
            "raw" => {
                let template = match arguments.first() {
                    Some(MacroValue::Array(values)) => values.snapshot(),
                    Some(other) => {
                        return Err(MacroError::new(
                            span,
                            "macro-argument-type",
                            format!(
                                "String.raw template must be an Array, got {}",
                                other.type_description()
                            ),
                        ));
                    }
                    None => {
                        return Err(MacroError::new(
                            span,
                            "macro-argument-type",
                            "String.raw requires a template array",
                        ));
                    }
                };
                let mut result = Vec::new();
                for (index, segment) in template.iter().enumerate() {
                    result.extend(
                        macro_value_to_string(segment, span)?
                            .units()
                            .iter()
                            .copied(),
                    );
                    if let Some(substitution) = arguments.get(index + 1) {
                        result.extend(
                            macro_value_to_string(substitution, span)?
                                .units()
                                .iter()
                                .copied(),
                        );
                    }
                }
                Ok(string_value(result))
            }
            _ => Err(unsupported_static("String", name, span)),
        }
    }

    pub(in crate::macros) fn call_value_method(
        &mut self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match receiver {
            receiver @ (MacroValue::Int(_) | MacroValue::UInt(_)) => {
                self.call_int_method(span, receiver, name, arguments)
            }
            MacroValue::Float(value) => self.call_float_method(span, value, name, arguments),
            receiver @ (MacroValue::String(_) | MacroValue::UnpairedString(_)) => {
                self.call_string_method(span, receiver, name, arguments)
            }
            MacroValue::Boolean(value) => match name {
                "toString" => Ok(MacroValue::String(if value {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                })),
                _ => Err(unsupported_method("Boolean", name, span)),
            },
            MacroValue::Error(error) => match name {
                "toString" => Ok(MacroValue::String(error_to_display(&error.borrow()))),
                _ => Err(unsupported_method("Error", name, span)),
            },
            MacroValue::RegExp(regex) => self.call_regexp_method(span, regex, name, arguments),
            receiver @ (MacroValue::Array(_)
            | MacroValue::Map(_)
            | MacroValue::Set(_)
            | MacroValue::Iterator(_)) => {
                self.call_collection_method_values(span, receiver, name, &arguments)
            }
            MacroValue::Process => self.call_process_method(span, name, arguments),
            MacroValue::Class(class) => self.call_class_static(span, class, name, arguments),
            MacroValue::Instance(instance) => {
                self.call_instance_method(span, instance, name, arguments)
            }
            MacroValue::Date(date) => super::time::call_date_method(span, date, name, &arguments),
            MacroValue::Promise(handle) => self.call_promise_method(span, handle, name, &arguments),
            MacroValue::NativeObject(object) => {
                self.call_native_method(span, &object, name, arguments)
            }
            MacroValue::EnumValue(value) => {
                if let Some(closure) = value
                    .fields
                    .iter()
                    .find(|(field, _)| field == name)
                    .and_then(|(_, field_value)| match field_value {
                        MacroValue::Closure(closure) => Some(closure.clone()),
                        _ => None,
                    })
                {
                    return self.invoke_closure(&closure, arguments, span);
                }
                Err(unsupported_method(&value.enum_name, name, span))
            }
            MacroValue::Opaque(text) => {
                if let Some(class) = text.strip_prefix("stdclass:") {
                    return self.call_std_class_static(span, class, name, arguments);
                }
                if let Some(enum_name) = text.strip_prefix("enum:") {
                    return self.call_std_enum_method(span, enum_name, name, arguments);
                }
                Err(unsupported_method(
                    MacroValue::Opaque(text).type_description(),
                    name,
                    span,
                ))
            }
            other => Err(unsupported_method(other.type_description(), name, span)),
        }
    }

    pub(in crate::macros) fn call_std_class_static(
        &mut self,
        span: Span,
        class: &str,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match class {
            "Date" => super::time::call_date_static(span, name, &arguments),
            "Json" => super::encoding::call_json_static(span, name, &arguments),
            "Base64" => super::encoding::call_base64_static(self, span, name, &arguments),
            "Promise" => self.call_promise_static(span, name, arguments),
            "AbortSignal" => self.call_abort_signal_static(span, name, arguments),
            "Timer" => self.call_timer_static(span, name, arguments),
            other => Err(unsupported_static(other, name, span)),
        }
    }

    pub(in crate::macros) fn call_std_enum_method(
        &mut self,
        span: Span,
        enum_name: &str,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match enum_name {
            "JsonValue" => super::encoding::construct_json_value(span, name, &arguments),
            "TextEncoding" => {
                super::encoding::call_text_encoding_static(self, span, name, &arguments)
            }
            "Promise.SettledResult" => self.construct_settled_result(span, name, &arguments),
            other => Err(unsupported_method(other, name, span)),
        }
    }

    fn call_int_method(
        &self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let (signed, unsigned): (Option<i64>, Option<u64>) = match &receiver {
            MacroValue::Int(value) => (Some(*value), None),
            MacroValue::UInt(value) => (None, Some(*value)),
            _ => unreachable!(),
        };
        match name {
            "toString" => {
                let radix = primitive_to_string_radix(span, &arguments)?;
                let text = match (signed, unsigned) {
                    (Some(value), _) => signed_to_string_radix(value, radix),
                    (_, Some(value)) => unsigned_to_string_radix(value, radix),
                    _ => unreachable!(),
                };
                Ok(MacroValue::String(text))
            }
            "toFloat" => {
                let value = signed
                    .map(|value| value as f64)
                    .or_else(|| unsigned.map(|value| value as f64))
                    .unwrap_or(0.0);
                Ok(MacroValue::Float(value))
            }
            "toInt8" | "toInt16" | "toInt32" | "toInt64" | "toUInt8" | "toUInt16" | "toUInt32"
            | "toUInt64" => {
                let value = signed
                    .map(i128::from)
                    .or_else(|| unsigned.map(i128::from))
                    .unwrap_or(0);
                let (min, max) = match name {
                    "toInt8" => (i128::from(i8::MIN), i128::from(i8::MAX)),
                    "toInt16" => (i128::from(i16::MIN), i128::from(i16::MAX)),
                    "toInt32" => (i128::from(i32::MIN), i128::from(i32::MAX)),
                    "toInt64" => (i128::from(i64::MIN), i128::from(i64::MAX)),
                    "toUInt8" => (0, i128::from(u8::MAX)),
                    "toUInt16" => (0, i128::from(u16::MAX)),
                    "toUInt32" => (0, i128::from(u32::MAX)),
                    "toUInt64" => (0, i128::from(u64::MAX)),
                    _ => unreachable!(),
                };
                if value < min || value > max {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("{name} target range overflow"),
                    ));
                }
                if name.starts_with("toUInt") {
                    Ok(MacroValue::UInt(value as u64))
                } else {
                    Ok(MacroValue::Int(value as i64))
                }
            }
            _ => Err(unsupported_method("Int", name, span)),
        }
    }

    fn call_float_method(
        &self,
        span: Span,
        value: f64,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "isFinite" => Ok(MacroValue::Boolean(value.is_finite())),
            "isNaN" => Ok(MacroValue::Boolean(value.is_nan())),
            "isInteger" => Ok(MacroValue::Boolean(
                value.is_finite() && value.fract() == 0.0,
            )),
            "toInt" => {
                if !value.is_finite()
                    || value.trunc() < i64::MIN as f64
                    || value.trunc() > i64::MAX as f64
                {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Float.toInt requires a finite value in the Int range",
                    ));
                }
                Ok(MacroValue::Int(value.trunc() as i64))
            }
            "toString" => {
                let radix = primitive_to_string_radix(span, &arguments)?;
                Ok(MacroValue::String(format_number_radix(value, radix)))
            }
            "toFixed" => {
                let digits = fraction_digits_argument(&arguments, 0, 0, 0, 100, span, "toFixed")?;
                Ok(MacroValue::String(format_to_fixed(value, digits)))
            }
            "toExponential" => {
                let digits = optional_fraction_digits(&arguments, 0, 100, span, "toExponential")?;
                Ok(MacroValue::String(format_exponential(value, digits)))
            }
            "toPrecision" => {
                let Some(precision) =
                    optional_fraction_digits(&arguments, 0, 100, span, "toPrecision")?
                else {
                    return Ok(MacroValue::String(format_number(value)));
                };
                if precision == 0 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Float.toPrecision precision must be between 1 and 100",
                    ));
                }
                Ok(MacroValue::String(format_precision(value, precision)))
            }
            _ => Err(unsupported_method("Float", name, span)),
        }
    }

    fn call_string_method(
        &mut self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let units = units_from_string_value(&receiver, span, "String method")?;
        let len = units.len();
        match name {
            "toString" => Ok(receiver),
            "at" => {
                let mut index = integer_argument(&arguments, 0, 0);
                if index < 0 {
                    index += len as i64;
                }
                if index < 0 || index >= len as i64 {
                    Ok(MacroValue::Undefined)
                } else {
                    Ok(string_value(vec![units[index as usize]]))
                }
            }
            "charAt" => {
                let index = integer_argument(&arguments, 0, 0);
                if index < 0 || index >= len as i64 {
                    Ok(MacroValue::String(String::new()))
                } else {
                    Ok(string_value(vec![units[index as usize]]))
                }
            }
            "charCodeAt" => {
                let index = integer_argument(&arguments, 0, 0);
                if index < 0 || index >= len as i64 {
                    Ok(MacroValue::Undefined)
                } else {
                    Ok(MacroValue::Int(i64::from(units[index as usize])))
                }
            }
            "codePointAt" => {
                let index = integer_argument(&arguments, 0, 0);
                if index < 0 || index >= len as i64 {
                    Ok(MacroValue::Undefined)
                } else {
                    let index = index as usize;
                    let first = units[index];
                    if is_high_surrogate(first)
                        && index + 1 < len
                        && is_low_surrogate(units[index + 1])
                    {
                        let code_point = 0x10000u32
                            + ((u32::from(first) - 0xD800) << 10)
                            + (u32::from(units[index + 1]) - 0xDC00);
                        Ok(MacroValue::Int(i64::from(code_point)))
                    } else {
                        Ok(MacroValue::Int(i64::from(first)))
                    }
                }
            }
            "startsWith" => {
                let search = string_argument(&arguments, 0, span, "startsWith")?;
                let position = clamp_index(integer_argument(&arguments, 1, 0), len);
                Ok(MacroValue::Boolean(units[position..].starts_with(&search)))
            }
            "endsWith" => {
                let search = string_argument(&arguments, 0, span, "endsWith")?;
                let end = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => len,
                    _ => clamp_index(integer_argument(&arguments, 1, 0), len),
                };
                Ok(MacroValue::Boolean(units[..end].ends_with(&search)))
            }
            "includes" => {
                let search = string_argument(&arguments, 0, span, "includes")?;
                let position = clamp_index(integer_argument(&arguments, 1, 0), len);
                Ok(MacroValue::Boolean(
                    find_subsequence(&units, &search, position).is_some(),
                ))
            }
            "indexOf" => {
                let search = string_argument(&arguments, 0, span, "indexOf")?;
                let position = clamp_index(integer_argument(&arguments, 1, 0), len);
                Ok(MacroValue::Int(
                    find_subsequence(&units, &search, position).map_or(-1, |index| index as i64),
                ))
            }
            "lastIndexOf" => {
                let search = string_argument(&arguments, 0, span, "lastIndexOf")?;
                let raw = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => len as i64,
                    _ => integer_argument(&arguments, 1, 0),
                };
                if raw < 0 {
                    Ok(MacroValue::Int(-1))
                } else {
                    let position = clamp_index(raw, len);
                    Ok(MacroValue::Int(
                        rfind_subsequence(&units, &search, position)
                            .map_or(-1, |index| index as i64),
                    ))
                }
            }
            "isWellFormed" => Ok(MacroValue::Boolean(is_well_formed(&units))),
            "toWellFormed" => Ok(string_value(to_well_formed(&units))),
            "slice" => {
                let raw_start = integer_argument(&arguments, 0, 0);
                let raw_end = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => len as i64,
                    _ => integer_argument(&arguments, 1, len as i64),
                };
                let start = relative_index(raw_start, len);
                let end = relative_index(raw_end, len);
                if start < end {
                    Ok(string_value(units[start..end].to_vec()))
                } else {
                    Ok(string_value(Vec::new()))
                }
            }
            "substring" => {
                let first = clamp_index(integer_argument(&arguments, 0, 0), len);
                let second = match arguments.get(1) {
                    None | Some(MacroValue::Undefined) => len,
                    _ => clamp_index(integer_argument(&arguments, 1, 0), len),
                };
                let (start, end) = if first <= second {
                    (first, second)
                } else {
                    (second, first)
                };
                Ok(string_value(units[start..end].to_vec()))
            }
            "concat" => {
                let mut result = units;
                for value in &arguments {
                    result.extend(macro_value_to_string(value, span)?.units().iter().copied());
                }
                Ok(string_value(result))
            }
            "repeat" => {
                let count = integer_argument(&arguments, 0, 0);
                if count < 0 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "String.repeat count must be non-negative",
                    ));
                }
                let count = count as usize;
                let total = units
                    .len()
                    .checked_mul(count)
                    .filter(|total| *total <= 16_777_216)
                    .ok_or_else(|| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            "String.repeat result is too large",
                        )
                    })?;
                let mut result = Vec::with_capacity(total);
                for _ in 0..count {
                    result.extend_from_slice(&units);
                }
                Ok(string_value(result))
            }
            "padStart" | "padEnd" => {
                let target = integer_argument(&arguments, 0, 0);
                if target <= len as i64 {
                    return Ok(string_value(units));
                }
                if target > 16_777_216 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "String padding result is too large",
                    ));
                }
                let target = target as usize;
                let filler = string_argument_or(&arguments, 1, " ", span, name)?;
                if filler.is_empty() {
                    return Ok(string_value(units));
                }
                let needed = target - len;
                let mut padding = Vec::with_capacity(needed);
                while padding.len() < needed {
                    let take = (needed - padding.len()).min(filler.len());
                    padding.extend_from_slice(&filler[..take]);
                }
                if name == "padStart" {
                    padding.extend_from_slice(&units);
                    Ok(string_value(padding))
                } else {
                    let mut result = units;
                    result.extend_from_slice(&padding);
                    Ok(string_value(result))
                }
            }
            "trim" | "trimStart" | "trimEnd" => {
                let mut start = 0;
                let mut end = len;
                if name != "trimEnd" {
                    while start < end && ecmascript_whitespace(units[start]) {
                        start += 1;
                    }
                }
                if name != "trimStart" {
                    while end > start && ecmascript_whitespace(units[end - 1]) {
                        end -= 1;
                    }
                }
                Ok(string_value(units[start..end].to_vec()))
            }
            "toLowerCase" => Ok(string_value(map_case(&units, false))),
            "toUpperCase" => Ok(string_value(map_case(&units, true))),
            "normalize" => {
                let form = match arguments.first() {
                    None | Some(MacroValue::Undefined) => "NFC".to_owned(),
                    Some(value) => macro_value_to_utf8_lossy(value, span)?,
                };
                if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "String.normalize form must be one of NFC, NFD, NFKC, NFKD",
                    ));
                }
                Ok(string_value(units))
            }
            "search" => {
                let regex = regex_argument(&arguments, 0, span, "search")?;
                let input: Utf16String = units.iter().copied().collect();
                let regex = regex.borrow();
                let index = regex
                    .find_from(&input, 0)
                    .and_then(|found| found.captures.first().copied().flatten())
                    .map_or(-1, |(start, _)| start as i64);
                Ok(MacroValue::Int(index))
            }
            "match" => {
                let regex_rc = regex_argument(&arguments, 0, span, "match")?;
                let input: Utf16String = units.iter().copied().collect();
                let mut regex = regex_rc.borrow_mut();
                if regex.global {
                    regex.set_last_index(0);
                    let mut matches = Vec::new();
                    let mut search_from = 0usize;
                    loop {
                        if search_from > len {
                            break;
                        }
                        let Some(found) = regex.find_from(&input, search_from) else {
                            break;
                        };
                        let (start, end) = found
                            .captures
                            .first()
                            .copied()
                            .flatten()
                            .unwrap_or((search_from, search_from));
                        matches.push(string_value(units[start..end].to_vec()));
                        if start == end {
                            if start >= len {
                                break;
                            }
                            search_from = start + 1;
                        } else {
                            search_from = end;
                        }
                    }
                    regex.set_last_index(0);
                    if matches.is_empty() {
                        Ok(MacroValue::Undefined)
                    } else {
                        Ok(MacroValue::Array(matches.into()))
                    }
                } else {
                    match regex.exec(&input) {
                        Some(found) => Ok(MacroValue::RegExpMatch(found)),
                        None => Ok(MacroValue::Undefined),
                    }
                }
            }
            "matchAll" => {
                let regex_rc = regex_argument(&arguments, 0, span, "matchAll")?;
                let regex = regex_rc.borrow().clone();
                if !regex.global {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "String.matchAll requires a global RegExp",
                    ));
                }
                let input: Utf16String = units.iter().copied().collect();
                let mut matches = Vec::new();
                let mut search_from = regex.last_index;
                loop {
                    if search_from > len {
                        break;
                    }
                    let Some(found) = regex.find_from(&input, search_from) else {
                        break;
                    };
                    let (start, end) = found
                        .captures
                        .first()
                        .copied()
                        .flatten()
                        .unwrap_or((search_from, search_from));
                    matches.push(MacroValue::RegExpMatch(found));
                    if start == end {
                        if start >= len {
                            break;
                        }
                        search_from = start + 1;
                    } else {
                        search_from = end;
                    }
                }
                Ok(MacroValue::Array(matches.into()))
            }
            "replace" | "replaceAll" => {
                self.call_string_replace(span, units, name == "replaceAll", arguments)
            }
            "split" => self.call_string_split(span, units, arguments),
            _ => Err(unsupported_method("String", name, span)),
        }
    }

    fn call_string_replace(
        &mut self,
        span: Span,
        units: Vec<u16>,
        replace_all: bool,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let search = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
        let replacement = arguments.get(1).cloned().unwrap_or(MacroValue::Undefined);
        match search {
            MacroValue::RegExp(regex_rc) => {
                let regex = regex_rc.borrow().clone();
                if replace_all && !regex.global {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "String.replaceAll requires a global RegExp",
                    ));
                }
                let global = replace_all || regex.global;
                let input: Utf16String = units.iter().copied().collect();
                let mut result = Vec::new();
                let mut last = 0usize;
                let mut search_from = 0usize;
                loop {
                    if search_from > units.len() {
                        break;
                    }
                    let Some(found) = regex.find_from(&input, search_from) else {
                        break;
                    };
                    let (start, end) = found
                        .captures
                        .first()
                        .copied()
                        .flatten()
                        .unwrap_or((search_from, search_from));
                    result.extend_from_slice(&units[last..start]);
                    let replacement_units =
                        self.evaluate_replacement(span, &found, &units, &replacement)?;
                    result.extend_from_slice(&replacement_units);
                    last = end;
                    if !global {
                        break;
                    }
                    if start == end {
                        if start >= units.len() {
                            break;
                        }
                        search_from = start + 1;
                    } else {
                        search_from = end;
                    }
                }
                result.extend_from_slice(&units[last..]);
                Ok(string_value(result))
            }
            other => {
                let needle = macro_value_to_string(&other, span)?.units().to_vec();
                let mut result = Vec::new();
                let mut last = 0usize;
                let mut search_from = 0usize;
                while let Some(position) = find_subsequence(&units, &needle, search_from) {
                    result.extend_from_slice(&units[last..position]);
                    let end = position + needle.len();
                    let found = MacroRegExpMatch {
                        input: units.iter().copied().collect(),
                        captures: vec![Some((position, end))],
                        named: Vec::new(),
                    };
                    let replacement_units =
                        self.evaluate_replacement(span, &found, &units, &replacement)?;
                    result.extend_from_slice(&replacement_units);
                    last = end;
                    if !replace_all {
                        break;
                    }
                    if needle.is_empty() {
                        if position >= units.len() {
                            break;
                        }
                        search_from = position + 1;
                    } else {
                        search_from = end;
                    }
                }
                result.extend_from_slice(&units[last..]);
                Ok(string_value(result))
            }
        }
    }

    fn evaluate_replacement(
        &mut self,
        span: Span,
        found: &MacroRegExpMatch,
        units: &[u16],
        replacement: &MacroValue,
    ) -> MacroResult<Vec<u16>> {
        if let MacroValue::Closure(closure) = replacement {
            let mut arguments = Vec::new();
            arguments.push(match_capture_value(found, 0));
            for index in 1..found.captures.len() {
                arguments.push(match_capture_value(found, index));
            }
            let offset = found
                .captures
                .first()
                .and_then(|capture| *capture)
                .map_or(0, |(start, _)| start);
            arguments.push(MacroValue::Int(offset as i64));
            arguments.push(MacroValue::from_utf16_string(
                units.iter().copied().collect(),
            ));
            let value = self.invoke_closure(closure, arguments, span)?;
            return Ok(macro_value_to_string(&value, span)?.units().to_vec());
        }
        let replacement_units = match replacement {
            MacroValue::Undefined => "undefined".encode_utf16().collect::<Vec<u16>>(),
            other => macro_value_to_string(other, span)?.units().to_vec(),
        };
        Ok(expand_replacement(&replacement_units, found, units))
    }

    fn call_string_split(
        &self,
        span: Span,
        units: Vec<u16>,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let limit = match arguments.get(1) {
            None | Some(MacroValue::Undefined) => u32::MAX,
            Some(value) => {
                let number = macro_number(value).unwrap_or(0.0);
                if number.is_nan() || number <= 0.0 {
                    0
                } else if number >= u32::MAX as f64 {
                    u32::MAX
                } else {
                    number.trunc() as u32
                }
            }
        };
        let limit = limit as usize;
        if limit == 0 {
            return Ok(MacroValue::Array(Vec::new().into()));
        }
        match arguments.first() {
            None | Some(MacroValue::Undefined) => {
                Ok(MacroValue::Array(vec![string_value(units)].into()))
            }
            Some(MacroValue::RegExp(regex_rc)) => {
                let regex = regex_rc.borrow().clone();
                let input: Utf16String = units.iter().copied().collect();
                let mut result: Vec<MacroValue> = Vec::new();
                let mut last = 0usize;
                let mut search_from = 0usize;
                let mut empty_at_end = false;
                while result.len() < limit {
                    if search_from > units.len() {
                        break;
                    }
                    let Some(found) = regex.find_from(&input, search_from) else {
                        break;
                    };
                    let (start, end) = found
                        .captures
                        .first()
                        .copied()
                        .flatten()
                        .unwrap_or((search_from, search_from));
                    if start == end && start == last {
                        if start >= units.len() {
                            break;
                        }
                        search_from = start + 1;
                        continue;
                    }
                    result.push(string_value(units[last..start].to_vec()));
                    if result.len() >= limit {
                        return Ok(MacroValue::Array(result.into()));
                    }
                    last = end;
                    for group in 1..found.captures.len() {
                        if result.len() >= limit {
                            return Ok(MacroValue::Array(result.into()));
                        }
                        result.push(match_capture_value(&found, group));
                    }
                    empty_at_end = start == end && end == units.len();
                    if start == end {
                        if start >= units.len() {
                            break;
                        }
                        search_from = start + 1;
                    } else {
                        search_from = end;
                    }
                }
                if result.len() < limit && !empty_at_end {
                    result.push(string_value(units[last..].to_vec()));
                }
                Ok(MacroValue::Array(result.into()))
            }
            Some(separator) => {
                let separator = macro_value_to_string(separator, span)?.units().to_vec();
                let mut result: Vec<MacroValue> = Vec::new();
                if separator.is_empty() {
                    for unit in &units {
                        if result.len() >= limit {
                            break;
                        }
                        result.push(string_value(vec![*unit]));
                    }
                    return Ok(MacroValue::Array(result.into()));
                }
                let mut last = 0usize;
                let mut search_from = 0usize;
                while result.len() < limit {
                    let Some(position) = find_subsequence(&units, &separator, search_from) else {
                        break;
                    };
                    result.push(string_value(units[last..position].to_vec()));
                    last = position + separator.len();
                    search_from = last;
                }
                if result.len() < limit {
                    result.push(string_value(units[last..].to_vec()));
                }
                Ok(MacroValue::Array(result.into()))
            }
        }
    }

    fn call_regexp_method(
        &self,
        span: Span,
        regex: std::rc::Rc<std::cell::RefCell<MacroRegExp>>,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "exec" => {
                let input = utf16_argument(&arguments, 0, span)?;
                let result = regex.borrow_mut().exec(&input);
                Ok(result
                    .map(MacroValue::RegExpMatch)
                    .unwrap_or(MacroValue::Undefined))
            }
            "test" => {
                let input = utf16_argument(&arguments, 0, span)?;
                let result = regex.borrow_mut().exec(&input).is_some();
                Ok(MacroValue::Boolean(result))
            }
            "toString" => Ok(MacroValue::String(regex.borrow().display())),
            _ => Err(unsupported_method("RegExp", name, span)),
        }
    }

    fn call_process_method(
        &self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getArguments" => {
                let values = std::env::args().map(MacroValue::String).collect::<Vec<_>>();
                Ok(MacroValue::Array(values.into()))
            }
            "getEnvironmentVariable" => {
                let name = match arguments.first() {
                    Some(value) => macro_value_to_utf8_lossy(value, span)?,
                    None => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Process.getEnvironmentVariable requires a name",
                        ));
                    }
                };
                match std::env::var(name) {
                    Ok(value) => Ok(MacroValue::String(value)),
                    Err(_) => Ok(MacroValue::Undefined),
                }
            }
            "getCurrentWorkingDirectory" => match std::env::current_dir() {
                Ok(path) => Ok(MacroValue::String(path.to_string_lossy().into_owned())),
                Err(error) => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("Process.getCurrentWorkingDirectory failed: {error}"),
                )),
            },
            "exit" => {
                let code = arguments
                    .first()
                    .map(|value| macro_number(value).unwrap_or(0.0))
                    .unwrap_or(0.0);
                Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "Process.exit({}) is not allowed in macro execution",
                        format_number(code)
                    ),
                ))
            }
            _ => Err(unsupported_method("Process", name, span)),
        }
    }

    pub(in crate::macros) fn construct_error(
        &self,
        span: Span,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let message = match arguments.first() {
            None | Some(MacroValue::Undefined) => String::new(),
            Some(value) => macro_value_to_utf8_lossy(value, span)?,
        };
        let cause = match arguments.get(1) {
            None | Some(MacroValue::Undefined) => None,
            Some(value) => Some(value.clone()),
        };
        Ok(MacroValue::Error(std::rc::Rc::new(
            std::cell::RefCell::new(MacroErrorValue {
                name: "Error".to_owned(),
                message,
                cause,
                stack: None,
            }),
        )))
    }

    pub(in crate::macros) fn construct_regexp(
        &self,
        span: Span,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        let pattern = match arguments.first() {
            None | Some(MacroValue::Undefined) => String::new(),
            Some(value) => macro_value_to_utf8_lossy(value, span)?,
        };
        let flags = match arguments.get(1) {
            None | Some(MacroValue::Undefined) => String::new(),
            Some(value) => macro_value_to_utf8_lossy(value, span)?,
        };
        let regex = MacroRegExp::compile(&pattern, &flags)
            .map_err(|message| MacroError::new(span, "macro-execution", message))?;
        Ok(MacroValue::RegExp(std::rc::Rc::new(
            std::cell::RefCell::new(regex),
        )))
    }
}
