//! Safe Rust implementation of the synchronous standard library surface.
#![allow(clippy::needless_return)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::{date, encoding, float_fmt, int_fmt, math, parse, process, string, unicode};

use super::abi::{VmObjKind, VmValue};
use super::error::{self, trap};
use super::heap::{HeapObject, RootGuard, VmDate};
use super::{alloc_object, with_heap};

fn local_date_components(milliseconds: f64) -> Option<date::Components> {
    super::abi::platform::local_components(milliseconds)
}

fn local_offset_minutes(milliseconds: f64) -> i64 {
    super::abi::platform::local_offset_minutes(milliseconds)
}

fn local_milliseconds(components: &date::Components) -> Option<f64> {
    super::abi::platform::local_from_parts(components)
}

pub const ITERATOR_RESULT: u32 = 0xFFFF_FFF0;
pub const JSON_VALUE: u32 = 0xFFFF_FFE0;
pub const ORDERING: u32 = 0xFFFF_FFD0;
pub const MONTH: u32 = 0xFFFF_FFC0;
pub const WEEKDAY: u32 = 0xFFFF_FFB0;
pub const BASE64_ALPHABET: u32 = 0xFFFF_FFA0;
pub const TEXT_ENCODING: u32 = 0xFFFF_FF90;
pub const PROMISE_SETTLED_RESULT: u32 = 0xFFFF_FF80;
pub const SETTLE_MODE: u32 = 0xFFFF_FF70;
/// Reserved type id for the built-in `Error` class. Subclasses lowered as
/// ordinary heap objects point their `parent_type_id` here so `instanceof`
/// and method lookup share one synthetic `Error` metadata entry.
pub const ERROR_TYPE_ID: u32 = 0xFFFF_FF00;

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
fn unordered() -> VmValue {
    super::collections::standard_enum(
        "Ordering",
        ORDERING,
        &["Less", "Equal", "Greater", "Unordered"],
        3,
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

#[path = "console_process.rs"]
mod console_process;
#[path = "date.rs"]
mod date_impl;
#[path = "encoding.rs"]
mod encoding_impl;
#[path = "math.rs"]
mod math_impl;
#[path = "primitive.rs"]
mod primitive_impl;
mod program_args;
#[path = "string.rs"]
mod string_impl;

pub(crate) use console_process::*;
pub(crate) use date_impl::*;
pub(crate) use encoding_impl::*;
pub(crate) use math_impl::*;
pub(crate) use primitive_impl::*;
pub(crate) use program_args::set_program_args;
pub(crate) use string_impl::*;
