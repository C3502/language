use super::*;
use crate::vm::error::{error_pending, raise, std_error_new};

fn raise_error(message: &str) -> VmValue {
    raise(std_error_new("Error", message));
    VmValue::undefined()
}

fn parse_int_builtin(name: &str, args: &[VmValue]) -> VmValue {
    let radix = args.get(1).and_then(|v| v.as_int()).unwrap_or(10);
    if !(2..=36).contains(&radix) {
        trap(&format!("radix {radix} is out of range 2..36"));
    }
    let Some(value) = args
        .first()
        .copied()
        .filter(|value| crate::vm::primitive::is_string(*value))
    else {
        return raise_error(&format!("{name} expects a String"));
    };
    let text = string_bytes(value, "String");
    let range = match name {
        "Int.parse" => Some((i64::MIN, i64::MAX)),
        "Int.Int8.parse" => Some((i64::from(i8::MIN), i64::from(i8::MAX))),
        "Int.Int16.parse" => Some((i64::from(i16::MIN), i64::from(i16::MAX))),
        "Int.Int32.parse" => Some((i64::from(i32::MIN), i64::from(i32::MAX))),
        "Int.UInt8.parse" => Some((0, i64::from(u8::MAX))),
        "Int.UInt16.parse" => Some((0, i64::from(u16::MAX))),
        "Int.UInt32.parse" => Some((0, i64::from(u32::MAX))),
        "Int.UInt64.parse" => Some((0, i64::MAX)),
        _ => None,
    };
    match parse::int(&text, radix) {
        Ok(value) => {
            if range.is_some_and(|(min, max)| !(min..=max).contains(&value)) {
                raise_error(&format!("{name}: value out of range"))
            } else {
                VmValue::int(value)
            }
        }
        Err(error) => raise_error(&error.message(name)),
    }
}

fn parse_float_builtin(name: &str, args: &[VmValue]) -> VmValue {
    let Some(value) = args
        .first()
        .copied()
        .filter(|value| crate::vm::primitive::is_string(*value))
    else {
        return raise_error(&format!("{name} expects a String"));
    };
    let text = string_bytes(value, "String");
    match parse::float(&text) {
        Ok(value) => VmValue::float(value),
        Err(crate::core::parse::ParseError::Empty) => raise_error(&format!("{name}: empty string")),
        Err(_) => raise_error(&format!(
            "{name}: invalid float \"{}\"",
            String::from_utf8_lossy(&text)
        )),
    }
}

pub fn primitive_member_get(value: VmValue, name: &str) -> VmValue {
    crate::vm::object::bound_method(value, name)
}
fn primitive_to_string(value: VmValue, args: &[VmValue]) -> VmValue {
    if value.is_int() {
        let radix = args.first().and_then(|v| v.as_int()).unwrap_or(10);
        crate::vm::primitive::str_from_str(
            &int_fmt::to_string_radix(value.as_int().unwrap(), radix)
                .unwrap_or_else(|| trap("toString radix out of range")),
        )
    } else if value.is_float() {
        let value = value.as_float().unwrap();
        if let Some(radix) = args.first().and_then(|v| v.as_int()) {
            if !(2..=36).contains(&radix) {
                trap("toString radix out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_string_radix(value, radix as u32)
                    .unwrap_or_else(|_| trap("toString radix out of range")),
            )
        } else {
            crate::vm::primitive::str_from_str(&float_fmt::to_string(value))
        }
    } else {
        crate::vm::primitive::to_string(value)
    }
}
pub fn primitive_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "toString" => primitive_to_string(receiver, args),
        "clone" => receiver,
        "equals" => VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::eq(receiver, *v)),
        ),
        "compareTo" => {
            let other = args.first().copied().unwrap_or_else(VmValue::undefined);
            let left = number(receiver);
            let right = number(other);
            left.partial_cmp(&right).map_or_else(unordered, ordering)
        }
        "hashCode" => {
            if receiver.is_int() {
                receiver
            } else if let Some(value) = receiver.as_bool() {
                VmValue::int(if value { 1 } else { 0 })
            } else {
                VmValue::int(crate::vm::primitive::float_hash_code(number(receiver)))
            }
        }
        "toFixed" => {
            let digits = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            if !(0..=100).contains(&digits) {
                trap("toFixed digits out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_fixed(number(receiver), digits as u32)
                    .unwrap_or_else(|_| trap("toFixed failed")),
            )
        }
        "toExponential" => {
            let digits = args.first().and_then(|v| v.as_int());
            if digits.is_some_and(|v| !(-1..=100).contains(&v)) {
                trap("toExponential digits out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_exponential(
                    number(receiver),
                    digits.and_then(|v| (v >= 0).then_some(v as u32)),
                )
                .unwrap_or_else(|_| trap("toExponential failed")),
            )
        }
        "toPrecision" => {
            let precision = args.first().and_then(|v| v.as_int());
            if precision == Some(0) || precision.is_some_and(|v| !(-1..=100).contains(&v)) {
                trap("toPrecision precision out of range");
            }
            crate::vm::primitive::str_from_str(
                &float_fmt::to_precision(
                    number(receiver),
                    precision.and_then(|v| (v >= 0).then_some(v as u32)),
                )
                .unwrap_or_else(|_| trap("toPrecision failed")),
            )
        }
        "isFinite" => VmValue::bool(number(receiver).is_finite()),
        "isNaN" => VmValue::bool(number(receiver).is_nan()),
        "isInteger" => {
            VmValue::bool(number(receiver).is_finite() && number(receiver).fract() == 0.0)
        }
        "isSafeInteger" => VmValue::bool(
            number(receiver).is_finite()
                && number(receiver).fract() == 0.0
                && number(receiver).abs() <= 9_007_199_254_740_991.0,
        ),
        _ => trap(&format!("primitive method not found: {name}")),
    }
}
pub fn primitive_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "String.fromCharCode" => crate::vm::primitive::str_from_utf16_units(
            &args
                .iter()
                .map(|value| int_arg(*value, "String.fromCharCode expects Int") as u16)
                .collect::<Vec<_>>(),
        ),
        "String.fromCodePoint" => {
            let mut units = Vec::new();
            for value in args {
                let code = int_arg(*value, "String.fromCodePoint expects Int");
                if !(0..=0x10FFFF).contains(&code) {
                    trap("invalid code point");
                }
                if code >= 0x10000 {
                    let value = (code - 0x10000) as u32;
                    units.push((0xD800 + (value >> 10)) as u16);
                    units.push((0xDC00 + (value & 0x3FF)) as u16);
                } else {
                    units.push(code as u16);
                }
            }
            crate::vm::primitive::str_from_utf16_units(&units)
        }
        "Array.from" => {
            if let Some(value) = args.first().copied() {
                let Some(mapper) = args.get(1).copied().filter(|value| !value.is_undefined())
                else {
                    return crate::vm::collections::iterable_to_array(value);
                };
                let mut roots = RootGuard::new_many(&[value, mapper]);
                let source = crate::vm::collections::iterable_to_array(value);
                if error_pending() {
                    return VmValue::undefined();
                }
                let source_index = roots.push(source);
                let result = crate::vm::array::array_new(&[]);
                let result_index = roots.push(result);
                for (index, element) in
                    crate::vm::array::items_snapshot(roots.get(source_index).unwrap_or(source))
                        .into_iter()
                        .enumerate()
                {
                    let mapped = crate::vm::object::call_value(
                        roots.get(1).unwrap_or(mapper),
                        &[element, VmValue::int(index as i64)],
                    );
                    if error_pending() {
                        return VmValue::undefined();
                    }
                    crate::vm::array::array_push(
                        roots.get(result_index).unwrap_or(result),
                        &[mapped],
                    );
                }
                roots.get(result_index).unwrap_or(result)
            } else {
                crate::vm::array::array_new(&[])
            }
        }
        "Int" => VmValue::int(args.first().map_or(0, |v| {
            v.as_int()
                .or_else(|| v.as_float().map(|x| x as i64))
                .or_else(|| v.as_bool().map(i64::from))
                .unwrap_or_else(|| trap("cannot convert value to Int"))
        })),
        "Float" => VmValue::float(args.first().map_or(0.0, |value| number(*value))),
        "Boolean" => VmValue::bool(
            args.first()
                .is_some_and(|v| crate::vm::primitive::truthy(*v)),
        ),
        "String" => crate::vm::primitive::to_string(
            args.first().copied().unwrap_or_else(VmValue::undefined),
        ),
        "Error" => crate::vm::error::std_error_create(args),
        "Int.parse" | "Int.Int8.parse" | "Int.Int16.parse" | "Int.Int32.parse"
        | "Int.UInt8.parse" | "Int.UInt16.parse" | "Int.UInt32.parse" | "Int.UInt64.parse" => {
            parse_int_builtin(name, args)
        }
        "Float.parse" | "Float.Float32.parse" => parse_float_builtin(name, args),
        "Int.getMinValue" => VmValue::int(i64::MIN),
        "Int.getMaxValue" => VmValue::int(i64::MAX),
        "Float.getEpsilon" => VmValue::float(f64::EPSILON),
        "Float.getMinValue" => VmValue::float(f64::from_bits(1)),
        "Float.getMaxValue" => VmValue::float(f64::MAX),
        "Float.getNaN" => VmValue::float(f64::NAN),
        "Float.getPositiveInfinity" => VmValue::float(f64::INFINITY),
        "Float.getNegativeInfinity" => VmValue::float(f64::NEG_INFINITY),
        _ => trap(&format!("unknown primitive builtin: {name}")),
    }
}
