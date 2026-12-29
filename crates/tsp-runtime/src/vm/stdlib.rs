//! Safe Rust implementation of the synchronous standard library surface.
//!
//! This module intentionally contains no FFI shims.  Every operation delegates
//! to the portable `core` implementation and uses VM handles for heap values.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::{date, encoding, float_fmt, int_fmt, math, parse, process, string, unicode};

use super::abi::{VmObjKind, VmValue};
use super::error::{self, trap};
use super::heap::{HeapObject, RootGuard, VmDate};
use super::{alloc_object, with_heap};

pub const ITERATOR_RESULT: u32 = 0xFFFF_FFF0;
pub const JSON_VALUE: u32 = 0xFFFF_FFE0;
pub const ORDERING: u32 = 0xFFFF_FFD0;
pub const MONTH: u32 = 0xFFFF_FFC0;
pub const WEEKDAY: u32 = 0xFFFF_FFB0;
pub const BASE64_ALPHABET: u32 = 0xFFFF_FFA0;
pub const TEXT_ENCODING: u32 = 0xFFFF_FF90;
pub const PROMISE_SETTLED_RESULT: u32 = 0xFFFF_FF80;
pub const SETTLE_MODE: u32 = 0xFFFF_FF70;

fn string_bytes(value: VmValue, label: &str) -> Vec<u8> {
    super::primitive::as_string_bytes(value).unwrap_or_else(|| trap(label))
}
fn string_arg(args: &[VmValue], index: usize, label: &str) -> VmValue {
    let value = args.get(index).copied().unwrap_or_else(VmValue::undefined);
    if !super::primitive::is_string(value) {
        trap(label);
    }
    value
}
fn int_arg(value: VmValue, label: &str) -> i64 {
    value.as_int().unwrap_or_else(|| trap(label))
}
fn number(value: VmValue) -> f64 {
    value
        .as_float()
        .or_else(|| value.as_int().map(|v| v as f64))
        .unwrap_or_else(|| trap("expected a number"))
}
fn string_array(values: Vec<Vec<u8>>) -> VmValue {
    let mut roots = RootGuard::new_many(&[]);
    let mut items = Vec::with_capacity(values.len());
    for value in values {
        let item = super::primitive::str_from_bytes(&value);
        roots.push(item);
        items.push(item);
    }
    super::array::array_new(&items)
}
fn units(value: VmValue) -> Vec<u16> {
    (0..super::primitive::str_utf16_len(value))
        .map(|i| super::primitive::str_char_code_at(value, i as i64).unwrap_or(0) as u16)
        .collect()
}
fn find_units(value: VmValue, needle: VmValue, start: i64) -> i64 {
    let haystack = units(value);
    let needle = units(needle);
    if needle.is_empty() {
        return start.clamp(0, haystack.len() as i64);
    }
    let start = start.max(0) as usize;
    haystack
        .get(start..)
        .and_then(|tail| {
            tail.windows(needle.len())
                .position(|part| part == needle)
                .map(|offset| (offset + start) as i64)
        })
        .unwrap_or(-1)
}
fn ordering(left: std::cmp::Ordering) -> VmValue {
    super::collections::standard_enum(
        "Ordering",
        ORDERING,
        &["Less", "Equal", "Greater", "Unordered"],
        match left {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Greater => 2,
        },
        &[],
    )
}
fn callable(value: VmValue) -> bool {
    matches!(
        value
            .as_obj()
            .and_then(|id| with_heap(|h| h.object(id).map(|o| o.kind()))),
        Some(
            VmObjKind::Closure
                | VmObjKind::BoundMethod
                | VmObjKind::Builtin
                | VmObjKind::MethodGroup
        )
    )
}

pub fn string_member_get(receiver: VmValue, name: &str) -> VmValue {
    if name == "length" {
        return VmValue::int(super::primitive::str_utf16_len(receiver) as i64);
    }
    super::object::bound_method(receiver, name)
}

fn replace_callback(receiver: VmValue, search: VmValue, callback: VmValue, all: bool) -> VmValue {
    let source_len = super::primitive::str_utf16_len(receiver) as i64;
    let needle_len = super::primitive::str_utf16_len(search) as i64;
    let mut cursor = 0i64;
    let mut output = super::primitive::str_from_str("");
    let mut replaced = false;
    let mut roots = RootGuard::new_many(&[receiver, search, callback, output]);
    loop {
        let found = super::primitive::str_slice_units(receiver, cursor, source_len);
        let relative = super::primitive::str_slice_units(
            found,
            0,
            super::primitive::str_utf16_len(found) as i64,
        );
        let pos = find_units(relative, search, 0);
        if pos < 0 {
            break;
        }
        let absolute = cursor + pos;
        let matched = super::primitive::str_slice_units(receiver, absolute, absolute + needle_len);
        let replacement =
            super::object::call_value(callback, &[matched, VmValue::int(absolute), receiver]);
        let replacement = super::primitive::to_string(replacement);
        let prefix = super::primitive::str_slice_units(receiver, cursor, absolute);
        output = super::primitive::str_concat(output, prefix);
        output = super::primitive::str_concat(output, replacement);
        roots.set(3, output);
        replaced = true;
        if !all {
            cursor = absolute + needle_len;
            break;
        }
        cursor = if needle_len == 0 {
            absolute + 1
        } else {
            absolute + needle_len
        };
        if cursor > source_len {
            break;
        }
    }
    if !replaced {
        return receiver;
    }
    super::primitive::str_concat(
        output,
        super::primitive::str_slice_units(receiver, cursor, source_len),
    )
}

pub fn string_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let text = string_bytes(receiver, "expected a String");
    match name {
        "toString" | "clone" => receiver,
        "iterator" => super::collections::iterator_new(receiver, 0),
        "equals" => VmValue::bool(
            args.first()
                .is_some_and(|v| super::primitive::str_eq(receiver, *v)),
        ),
        "compareTo" => ordering(
            super::primitive::str_cmp(
                receiver,
                args.first().copied().unwrap_or_else(VmValue::undefined),
            )
            .cmp(&0),
        ),
        "hashCode" => VmValue::int(super::primitive::string_hash_bytes(&text) as i64),
        "charAt" => {
            let i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            if i < 0 || i >= super::primitive::str_utf16_len(receiver) as i64 {
                super::primitive::str_from_str("")
            } else {
                super::primitive::str_index(receiver, VmValue::int(i))
            }
        }
        "charCodeAt" => VmValue::int(
            super::primitive::str_char_code_at(
                receiver,
                args.first().and_then(|v| v.as_int()).unwrap_or(0),
            )
            .map_or(-1, i64::from),
        ),
        "codePointAt" => {
            let i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let Some(u) = super::primitive::str_char_code_at(receiver, i) else {
                return VmValue::undefined();
            };
            if (0xD800..=0xDBFF).contains(&u)
                && super::primitive::str_char_code_at(receiver, i + 1)
                    .is_some_and(|v| (0xDC00..=0xDFFF).contains(&v))
            {
                VmValue::int(
                    0x10000
                        + ((u - 0xD800) << 10) as i64
                        + (super::primitive::str_char_code_at(receiver, i + 1).unwrap() - 0xDC00)
                            as i64,
                )
            } else {
                VmValue::int(u as i64)
            }
        }
        "at" => {
            let mut i = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let len = super::primitive::str_utf16_len(receiver) as i64;
            if i < 0 {
                i += len;
            }
            if i < 0 || i >= len {
                VmValue::undefined()
            } else {
                super::primitive::str_index(receiver, VmValue::int(i))
            }
        }
        "slice" => {
            let len = super::primitive::str_utf16_len(receiver) as i64;
            let mut a = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let mut b = args.get(1).and_then(|v| v.as_int()).unwrap_or(len);
            if a < 0 {
                a = (len + a).max(0)
            } else {
                a = a.min(len)
            };
            if b < 0 {
                b = (len + b).max(0)
            } else {
                b = b.min(len)
            };
            super::primitive::str_slice_units(receiver, a, b.max(a))
        }
        "substring" => {
            let len = super::primitive::str_utf16_len(receiver) as i64;
            let mut a = args
                .first()
                .and_then(|v| v.as_int())
                .unwrap_or(0)
                .clamp(0, len);
            let mut b = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(len)
                .clamp(0, len);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            super::primitive::str_slice_units(receiver, a, b)
        }
        "concat" => args.iter().fold(receiver, |acc, v| {
            super::primitive::str_concat(acc, super::primitive::to_string(*v))
        }),
        "repeat" => super::primitive::str_from_bytes(
            &string::repeat(
                &text,
                int_arg(
                    args.first().copied().unwrap_or_else(VmValue::undefined),
                    "repeat expects an Int",
                ),
            )
            .unwrap_or_else(|_| trap("repeat count is invalid")),
        ),
        "padStart" | "padEnd" => {
            let target = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            let fill = args
                .get(1)
                .filter(|v| super::primitive::is_string(**v))
                .copied()
                .unwrap_or_else(|| super::primitive::str_from_str(" "));
            super::primitive::str_from_bytes(
                &string::pad(
                    &text,
                    &string_bytes(fill, "expected a String"),
                    target,
                    name == "padStart",
                )
                .unwrap_or_else(|_| trap("padding is too large")),
            )
        }
        "trim" => super::primitive::str_from_bytes(&unicode::trim(&text)),
        "trimStart" => super::primitive::str_from_bytes(&unicode::trim_start(&text)),
        "trimEnd" => super::primitive::str_from_bytes(&unicode::trim_end(&text)),
        "toUpperCase" => super::primitive::str_from_bytes(&unicode::to_uppercase(&text)),
        "toLowerCase" => super::primitive::str_from_bytes(&unicode::to_lowercase(&text)),
        "normalize" => {
            let form = match args
                .first()
                .and_then(|v| super::primitive::as_string_bytes(*v))
                .as_deref()
            {
                None | Some(b"NFC") => string::NORMALIZE_NFC,
                Some(b"NFD") => string::NORMALIZE_NFD,
                Some(b"NFKC") => string::NORMALIZE_NFKC,
                Some(b"NFKD") => string::NORMALIZE_NFKD,
                _ => trap("invalid normalization form"),
            };
            super::primitive::str_from_bytes(
                &string::normalize(&text, form).unwrap_or_else(|_| trap("normalization failed")),
            )
        }
        "isWellFormed" => VmValue::bool(unicode::to_well_formed(&text) == text),
        "toWellFormed" => super::primitive::str_from_bytes(&unicode::to_well_formed(&text)),
        "startsWith" | "endsWith" | "includes" => {
            let needle = string_bytes(
                string_arg(args, 0, "String argument expected"),
                "String argument expected",
            );
            let pos = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(if name == "endsWith" {
                    super::primitive::str_utf16_len(receiver) as i64
                } else {
                    0
                });
            let hu = units(receiver);
            let nu = units(string_arg(args, 0, "String argument expected"));
            let p = pos.clamp(0, hu.len() as i64) as usize;
            let ok = match name {
                "startsWith" => hu.get(p..p + nu.len()).is_some_and(|x| x == nu),
                "endsWith" => p >= nu.len() && hu[p - nu.len()..p] == nu,
                _ => (p..=hu.len().saturating_sub(nu.len())).any(|i| hu[i..i + nu.len()] == nu),
            };
            let _ = needle;
            VmValue::bool(ok)
        }
        "indexOf" | "lastIndexOf" => {
            let needle = string_arg(args, 0, "String argument expected");
            let n = units(needle);
            let h = units(receiver);
            let pos = args
                .get(1)
                .and_then(|v| v.as_int())
                .unwrap_or(if name == "lastIndexOf" {
                    h.len() as i64
                } else {
                    0
                })
                .clamp(0, h.len() as i64) as usize;
            let result = if n.is_empty() {
                pos
            } else if name == "indexOf" {
                (pos..=h.len().saturating_sub(n.len()))
                    .find(|i| h[*i..*i + n.len()] == n)
                    .unwrap_or(usize::MAX)
            } else {
                (0..=pos.min(h.len().saturating_sub(n.len())))
                    .rev()
                    .find(|i| h[*i..*i + n.len()] == n)
                    .unwrap_or(usize::MAX)
            };
            VmValue::int(if result == usize::MAX {
                -1
            } else {
                result as i64
            })
        }
        "split" => {
            if args
                .first()
                .is_some_and(|v| super::primitive::is_obj_kind(*v, VmObjKind::RegExp))
            {
                return super::regexp::regexp_call_method(
                    args[0],
                    "split",
                    &[receiver, args.get(1).copied().unwrap_or(VmValue::int(-1))],
                );
            }
            let sep = args
                .first()
                .map(|v| string_bytes(*v, "split expects a String"));
            string_array(string::split(
                &text,
                sep.as_deref(),
                args.get(1).and_then(|v| v.as_int()).unwrap_or(-1),
            ))
        }
        "replace" | "replaceAll" => {
            let search = args.first().copied().unwrap_or_else(VmValue::undefined);
            let repl = args.get(1).copied().unwrap_or_else(VmValue::undefined);
            let all = name == "replaceAll";
            if super::primitive::is_obj_kind(search, VmObjKind::RegExp) {
                return super::regexp::regexp_call_method(search, name, &[receiver, repl]);
            }
            if callable(repl) {
                replace_callback(receiver, search, repl, all)
            } else {
                super::primitive::str_from_bytes(
                    &string::replace_all(
                        &text,
                        &string_bytes(search, "replace expects a String"),
                        &string_bytes(super::primitive::to_string(repl), "replacement"),
                        all,
                    )
                    .unwrap_or_else(|_| trap("replace failed")),
                )
            }
        }
        "match" | "search" | "matchAll" => {
            let re = args.first().copied().unwrap_or_else(VmValue::undefined);
            super::regexp::regexp_call_method(re, name, &[receiver])
        }
        _ => trap(&format!("String method not found: {name}")),
    }
}

pub fn primitive_member_get(value: VmValue, name: &str) -> VmValue {
    super::object::bound_method(value, name)
}
fn primitive_to_string(value: VmValue, args: &[VmValue]) -> VmValue {
    if value.is_int() {
        let radix = args.first().and_then(|v| v.as_int()).unwrap_or(10);
        super::primitive::str_from_str(
            &int_fmt::to_string_radix(value.as_int().unwrap(), radix)
                .unwrap_or_else(|| trap("toString radix out of range")),
        )
    } else {
        super::primitive::str_from_str(&float_fmt::to_string(value.as_float().unwrap()))
    }
}
pub fn primitive_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "toString" => primitive_to_string(receiver, args),
        "clone" => receiver,
        "equals" => VmValue::bool(
            args.first()
                .is_some_and(|v| super::primitive::eq(receiver, *v)),
        ),
        "compareTo" => {
            let other = args.first().copied().unwrap_or_else(VmValue::undefined);
            ordering(
                number(receiver)
                    .partial_cmp(&number(other))
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        }
        "hashCode" => {
            if receiver.is_int() {
                receiver
            } else {
                VmValue::int(super::primitive::float_hash_code(number(receiver)))
            }
        }
        "toFixed" => {
            let digits = args.first().and_then(|v| v.as_int()).unwrap_or(0);
            if !(0..=100).contains(&digits) {
                trap("toFixed digits out of range");
            }
            super::primitive::str_from_str(
                &float_fmt::to_fixed(number(receiver), digits as u32)
                    .unwrap_or_else(|_| trap("toFixed failed")),
            )
        }
        "toExponential" => {
            let digits = args.first().and_then(|v| v.as_int());
            if digits.is_some_and(|v| !(-1..=100).contains(&v)) {
                trap("toExponential digits out of range");
            }
            super::primitive::str_from_str(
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
            super::primitive::str_from_str(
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
        "String.fromCharCode" => super::primitive::str_from_utf16_units(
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
            super::primitive::str_from_utf16_units(&units)
        }
        "Int" => VmValue::int(args.first().map_or(0, |v| {
            v.as_int()
                .or_else(|| v.as_float().map(|x| x as i64))
                .or_else(|| v.as_bool().map(i64::from))
                .unwrap_or_else(|| trap("cannot convert value to Int"))
        })),
        "Float" => VmValue::float(args.first().map_or(0.0, |value| number(*value))),
        "Boolean" => VmValue::bool(args.first().is_some_and(|v| super::primitive::truthy(*v))),
        "String" => {
            super::primitive::to_string(args.first().copied().unwrap_or_else(VmValue::undefined))
        }
        "Int.parse" => parse::int(
            &string_bytes(string_arg(args, 0, "Int.parse expects a String"), "String"),
            args.get(1).and_then(|v| v.as_int()).unwrap_or(10),
        )
        .map(VmValue::int)
        .unwrap_or_else(|_| super::error::std_error_new("Error", "invalid Int text")),
        "Float.parse" => parse::float(&string_bytes(
            string_arg(args, 0, "Float.parse expects a String"),
            "String",
        ))
        .map(VmValue::float)
        .unwrap_or_else(|_| super::error::std_error_new("Error", "invalid Float text")),
        "Int.getMinValue" => VmValue::int(i64::MIN),
        "Int.getMaxValue" => VmValue::int(i64::MAX),
        "Float.getEpsilon" => VmValue::float(f64::EPSILON),
        "Float.getMinValue" => VmValue::float(f64::MIN_POSITIVE),
        "Float.getMaxValue" => VmValue::float(f64::MAX),
        "Float.getNaN" => VmValue::float(f64::NAN),
        "Float.getPositiveInfinity" => VmValue::float(f64::INFINITY),
        "Float.getNegativeInfinity" => VmValue::float(f64::NEG_INFINITY),
        _ => trap(&format!("unknown primitive builtin: {name}")),
    }
}

pub fn math_call(name: &str, args: &[VmValue]) -> VmValue {
    let n = |i| number(args.get(i).copied().unwrap_or_else(VmValue::undefined));
    match name {
        "Math.PI" => VmValue::float(std::f64::consts::PI),
        "Math.E" => VmValue::float(std::f64::consts::E),
        "Math.LN2" => VmValue::float(std::f64::consts::LN_2),
        "Math.LN10" => VmValue::float(std::f64::consts::LN_10),
        "Math.LOG2E" => VmValue::float(std::f64::consts::LOG2_E),
        "Math.LOG10E" => VmValue::float(std::f64::consts::LOG10_E),
        "Math.SQRT1_2" => VmValue::float(std::f64::consts::FRAC_1_SQRT_2),
        "Math.SQRT2" => VmValue::float(std::f64::consts::SQRT_2),
        "Math.abs" => VmValue::float(math::absolute(n(0))),
        "Math.ceil" => VmValue::float(math::ceiling(n(0))),
        "Math.floor" => VmValue::float(math::floor(n(0))),
        "Math.round" => VmValue::float(math::round(n(0))),
        "Math.trunc" => VmValue::float(math::truncate(n(0))),
        "Math.sign" => VmValue::float(math::sign(n(0))),
        "Math.sqrt" => VmValue::float(math::square_root(n(0))),
        "Math.cbrt" => VmValue::float(math::cube_root(n(0))),
        "Math.pow" => VmValue::float(math::pow(n(0), n(1))),
        "Math.exp" => VmValue::float(math::exponential(n(0))),
        "Math.expm1" => VmValue::float(math::exponential_minus_one(n(0))),
        "Math.log" => VmValue::float(math::natural_logarithm(n(0))),
        "Math.log10" => VmValue::float(math::logarithm10(n(0))),
        "Math.log2" => VmValue::float(math::logarithm2(n(0))),
        "Math.log1p" => VmValue::float(math::natural_logarithm_one_plus(n(0))),
        "Math.sin" => VmValue::float(math::sine(n(0))),
        "Math.cos" => VmValue::float(math::cosine(n(0))),
        "Math.tan" => VmValue::float(math::tangent(n(0))),
        "Math.asin" => VmValue::float(math::arc_sine(n(0))),
        "Math.acos" => VmValue::float(math::arc_cosine(n(0))),
        "Math.atan" => VmValue::float(math::arc_tangent(n(0))),
        "Math.atan2" => VmValue::float(math::arc_tangent2(n(0), n(1))),
        "Math.sinh" => VmValue::float(math::hyperbolic_sine(n(0))),
        "Math.cosh" => VmValue::float(math::hyperbolic_cosine(n(0))),
        "Math.tanh" => VmValue::float(math::hyperbolic_tangent(n(0))),
        "Math.asinh" => VmValue::float(math::inverse_hyperbolic_sine(n(0))),
        "Math.acosh" => VmValue::float(math::inverse_hyperbolic_cosine(n(0))),
        "Math.atanh" => VmValue::float(math::inverse_hyperbolic_tangent(n(0))),
        "Math.hypot" => VmValue::float(math::hypotenuse(
            &args.iter().map(|v| number(*v)).collect::<Vec<_>>(),
        )),
        "Math.min" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::minimum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::INFINITY)),
        "Math.max" => args
            .iter()
            .map(|v| number(*v))
            .reduce(math::maximum)
            .map(VmValue::float)
            .unwrap_or(VmValue::float(f64::NEG_INFINITY)),
        "Math.clamp" => VmValue::float(
            math::clamp(n(0), n(1), n(2))
                .unwrap_or_else(|_| trap("Math.clamp lower bound exceeds upper bound")),
        ),
        "Math.imul" => VmValue::int(math::imul(
            int_arg(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "Math.imul expects Int",
            ),
            int_arg(
                args.get(1).copied().unwrap_or_else(VmValue::undefined),
                "Math.imul expects Int",
            ),
        )),
        "Math.clz32" => VmValue::int(math::clz32(int_arg(
            args.first().copied().unwrap_or_else(VmValue::undefined),
            "Math.clz32 expects Int",
        ))),
        "Math.fround" => VmValue::float((n(0) as f32) as f64),
        "Math.sumPrecise" => VmValue::float(math::sum_precise(
            &args.iter().map(|v| number(*v)).collect::<Vec<_>>(),
        )),
        "Math.random" => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            VmValue::float(((now >> 11) as f64) / ((1u64 << 53) as f64))
        }
        _ => trap(&format!("unknown Math builtin: {name}")),
    }
}

pub fn date_new(milliseconds: f64, utc: bool) -> VmValue {
    alloc_object(HeapObject::Date(VmDate { milliseconds, utc }))
}
fn date_value(value: VmValue) -> VmDate {
    match super::object::object_snapshot(value) {
        Some(HeapObject::Date(d)) => d,
        _ => trap("expected a Date value"),
    }
}
pub fn date_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Date.now" => date_new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            false,
        ),
        "Date.utc" => date_new(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            true,
        ),
        "Date.timestamp" => VmValue::int(
            date::checked_timestamp(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            )
            .unwrap_or(0),
        ),
        "Date.fromTimestamp" => date_new(
            int_arg(
                args.first().copied().unwrap_or_else(VmValue::undefined),
                "Date.fromTimestamp expects Int",
            ) as f64,
            false,
        ),
        "Date.parse" => {
            let parsed = date::parse_iso(&string_bytes(
                string_arg(args, 0, "Date.parse expects a String"),
                "String",
            ))
            .unwrap_or_else(|| trap("Date.parse: invalid date"));
            date_new(
                date::resolve(parsed, |y, m, d, h, mi, s| {
                    Some(date::utc_milliseconds(&date::Components {
                        year: y,
                        month_index: m,
                        day: d,
                        weekday: 0,
                        hour: h,
                        minute: mi,
                        second: s,
                        millisecond: 0,
                    }))
                })
                .unwrap_or_else(|| trap("invalid Date")),
                false,
            )
        }
        "Date.create" => {
            let year = int_arg(args[0], "Date.create year");
            let month = args[1]
                .as_int()
                .map(|v| v - 1)
                .unwrap_or_else(|| trap("Date.create month must be Int"));
            let day = int_arg(args[2], "Date.create day");
            let c = date::Components {
                year,
                month_index: month as i32,
                day: day as i32,
                weekday: 0,
                hour: args.get(3).map_or(0, |v| int_arg(*v, "hour")) as i32,
                minute: args.get(4).map_or(0, |v| int_arg(*v, "minute")) as i32,
                second: args.get(5).map_or(0, |v| int_arg(*v, "second")) as i32,
                millisecond: args.get(6).map_or(0, |v| int_arg(*v, "millisecond")) as i32,
            };
            if !date::valid_components(&c) {
                trap("Date.create: invalid calendar date")
            }
            date_new(date::utc_milliseconds(&c), false)
        }
        _ => trap(&format!("unknown Date builtin: {name}")),
    }
}
pub fn date_member_get(receiver: VmValue, name: &str) -> VmValue {
    super::object::bound_method(receiver, name)
}
pub fn date_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    let d = date_value(receiver);
    let c = date::utc_components(d.milliseconds);
    match name { "getTimestamp"|"hashCode" => VmValue::int(date::checked_timestamp(d.milliseconds).unwrap_or_else(|| trap("Date timestamp is outside Int range"))), "toString"|"toIsoString" => super::primitive::str_from_str(&date::format_iso(d.milliseconds)), "toUtc" => date_new(d.milliseconds,true), "toLocal" => date_new(d.milliseconds,false), "addMilliseconds" => date_new(d.milliseconds + int_arg(args.first().copied().unwrap_or_else(VmValue::undefined),"addMilliseconds") as f64,d.utc), "equals" => VmValue::bool(args.first().is_some_and(|v| matches!(super::object::object_snapshot(*v),Some(HeapObject::Date(o)) if o.milliseconds==d.milliseconds))), "compareTo" => { let o=date_value(args.first().copied().unwrap_or_else(VmValue::undefined)); ordering(d.milliseconds.partial_cmp(&o.milliseconds).unwrap_or(std::cmp::Ordering::Equal)) }, "getYear"=>VmValue::int(c.year), "getMonth"=>super::collections::standard_enum("Month",MONTH,&["January","February","March","April","May","June","July","August","September","October","November","December"],c.month_index as u32,&[]), "getDay"=>VmValue::int(c.day as i64), "getWeekday"=>super::collections::standard_enum("Weekday",WEEKDAY,&["Monday","Tuesday","Wednesday","Thursday","Friday","Saturday","Sunday"],c.weekday as u32,&[]), "getHour"=>VmValue::int(c.hour as i64), "getMinute"=>VmValue::int(c.minute as i64), "getSecond"=>VmValue::int(c.second as i64), "getMillisecond"=>VmValue::int(c.millisecond as i64), _=>trap(&format!("Date method not found: {name}")) }
}

pub fn encoding_builtin(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Base64.encode" => {
            let bytes = args
                .first()
                .map(|v| byte_values(*v))
                .unwrap_or_else(|| trap("Base64.encode expects a byte array"));
            let alphabet = if args.get(1).is_some_and(|v| v.as_int() == Some(1)) {
                encoding::Base64Alphabet::UrlSafe
            } else {
                encoding::Base64Alphabet::Standard
            };
            super::primitive::str_from_bytes(&encoding::base64_encode(&bytes, alphabet))
        }
        "Base64.decode" => {
            let text = string_bytes(
                string_arg(args, 0, "Base64.decode expects a String"),
                "String",
            );
            let alphabet = if args.get(1).is_some_and(|v| v.as_int() == Some(1)) {
                encoding::Base64Alphabet::UrlSafe
            } else {
                encoding::Base64Alphabet::Standard
            };
            match encoding::base64_decode(&text, alphabet) {
                Ok(bytes) => super::async_rt::promise_resolved(array_bytes(&bytes)),
                Err(_) => super::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    "Base64.decode: invalid base64 text",
                )),
            }
        }
        "TextEncoding.encode" => {
            let bytes = encoding::utf8_encode(&string_bytes(
                string_arg(args, 0, "TextEncoding.encode expects a String"),
                "String",
            ));
            array_bytes(&bytes)
        }
        "TextEncoding.decode" => {
            let bytes = byte_values(args.first().copied().unwrap_or_else(VmValue::undefined));
            match encoding::utf8_decode(&bytes) {
                Ok(text) => {
                    super::async_rt::promise_resolved(super::primitive::str_from_bytes(&text))
                }
                Err(_) => super::async_rt::promise_rejected(error::std_error_new(
                    "Error",
                    "TextEncoding.decode: invalid UTF-8",
                )),
            }
        }
        _ => trap(&format!("unknown encoding builtin: {name}")),
    }
}

pub fn promise_builtin(name: &str, args: &[VmValue]) -> VmValue {
    super::async_rt::promise_builtin(name, args)
}

pub fn timers_builtin(name: &str, args: &[VmValue]) -> VmValue {
    super::async_rt::timers_builtin(name, args)
}
fn byte_values(value: VmValue) -> Vec<u8> {
    match super::object::object_snapshot(value) {
        Some(HeapObject::Array(a)) => a
            .items
            .into_iter()
            .map(|v| (int_arg(v, "byte array elements must be Int") as u64 & 0xff) as u8)
            .collect(),
        Some(HeapObject::Tuple(t)) => t
            .items
            .into_iter()
            .map(|v| (int_arg(v, "byte array elements must be Int") as u64 & 0xff) as u8)
            .collect(),
        _ => trap("expected a byte array"),
    }
}
fn array_bytes(bytes: &[u8]) -> VmValue {
    super::array::array_new(
        &bytes
            .iter()
            .map(|b| VmValue::int(i64::from(*b)))
            .collect::<Vec<_>>(),
    )
}

pub fn console_info(args: &[VmValue]) -> VmValue {
    println!(
        "{}",
        args.iter()
            .map(|v| String::from_utf8_lossy(&super::primitive::value_to_string(*v)).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = process::flush_stdout();
    VmValue::undefined()
}
pub fn console_error(args: &[VmValue]) -> VmValue {
    eprintln!(
        "{}",
        args.iter()
            .map(|v| String::from_utf8_lossy(&super::primitive::value_to_string(*v)).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = process::flush_stderr();
    VmValue::undefined()
}
pub fn console_call(name: &str, args: &[VmValue]) -> VmValue {
    if name.ends_with("error") {
        console_error(args)
    } else {
        console_info(args)
    }
}
pub fn process_call(name: &str, args: &[VmValue]) -> VmValue {
    match name {
        "Process.getArguments" | "Process.args" => {
            PROGRAM_ARGS.with(|a| super::array::array_new(&a.borrow()))
        }
        "Process.getEnvironmentVariable" => process::environment(&String::from_utf8_lossy(
            &string_bytes(string_arg(args, 0, "environment name"), "String"),
        ))
        .map_or_else(VmValue::undefined, |v| super::primitive::str_from_str(&v)),
        "Process.getCurrentWorkingDirectory" | "Process.cwd" => process::current_dir().map_or_else(
            |_| trap("working directory is unavailable"),
            |p| super::primitive::str_from_str(&p.to_string_lossy()),
        ),
        "Process.exit" => process::exit(args.first().and_then(|v| v.as_int()).unwrap_or(0) as i32),
        _ => trap(&format!("unknown Process builtin: {name}")),
    }
}
thread_local! {static PROGRAM_ARGS: std::cell::RefCell<Vec<VmValue>>=const{std::cell::RefCell::new(Vec::new())};}
pub fn set_program_args(args: &[String]) {
    PROGRAM_ARGS.with(|a| {
        *a.borrow_mut() = args
            .iter()
            .map(|v| super::primitive::str_from_str(v))
            .collect()
    });
}

pub fn builtin_member(value: VmValue, name: &str) -> VmValue {
    super::object::member_get(value, name)
}
pub fn std_builtin(name: &str, _call: super::VmBuiltinFn) -> VmValue {
    super::object::builtin_new(name, _call)
}
pub fn collections_builtin(name: &str, args: &[VmValue]) -> VmValue {
    super::collections::collections_builtin(name, args)
}
pub fn call_json_builtin(name: &str, args: &[VmValue]) -> VmValue {
    super::json::call_json_builtin(name, args)
}
pub fn call_regexp_builtin(name: &str, args: &[VmValue]) -> VmValue {
    super::regexp::call_regexp_builtin(name, args)
}
pub fn error_member_get(receiver: VmValue, name: &str) -> VmValue {
    super::object::member_get(receiver, name)
}
pub fn error_call_method(receiver: VmValue, name: &str, args: &[VmValue]) -> VmValue {
    if name == "toString" {
        let e = match super::object::object_snapshot(receiver) {
            Some(HeapObject::Error(e)) => e,
            _ => trap("expected Error"),
        };
        let n = super::primitive::to_string(e.name);
        let m = super::primitive::to_string(e.message);
        if super::primitive::str_utf16_len(n) == 0 {
            m
        } else {
            super::primitive::str_concat(
                super::primitive::str_concat(n, super::primitive::str_from_str(": ")),
                m,
            )
        }
    } else if name == "equals" {
        VmValue::bool(
            args.first()
                .is_some_and(|v| super::primitive::eq(receiver, *v)),
        )
    } else {
        trap(&format!("Error method not found: {name}"))
    }
}
