//! Numeric coercion, constant conversion, and checked arithmetic helpers.
//!
//! Input: runtime values and raw operator operands.
//! Output: validated 64-bit integers, IEEE-754 floats, or evaluator signals.

use super::prelude::*;

/// Maximum number of elements an evaluator-created array may contain.
pub(super) const MAX_EVAL_ARRAY_LEN: usize = 1_000_000;
/// Maximum byte size of an evaluator-created string.
pub(super) const MAX_EVAL_STRING_BYTES: usize = 16 * 1024 * 1024;
use super::{EvalResult, Signal};

#[derive(Copy, Clone)]
pub(super) enum NumericArg {
    Int(i64),
    Float(f64),
}

pub(super) fn signal_error(signal: Signal) -> EvalError {
    match signal {
        Signal::Error(error) => error,
        Signal::Throw(value) => EvalError::UnhandledRejection(value),
        Signal::Return(_) => EvalError::Trap("unexpected return at module boundary".to_string()),
        Signal::Break(_) | Signal::Continue(_) => {
            EvalError::Trap("break or continue outside loop".to_string())
        }
    }
}

pub(super) fn eval_const(value: &CoreConst) -> RuntimeValue {
    match value {
        CoreConst::Int(value) => RuntimeValue::Int(*value),
        CoreConst::Float(bits) => RuntimeValue::Float(f64::from_bits(*bits)),
        CoreConst::String(value) => RuntimeValue::String(value.clone()),
        CoreConst::Bool(value) => RuntimeValue::Bool(*value),
        CoreConst::Null => RuntimeValue::Null,
        CoreConst::Undefined => RuntimeValue::Undefined,
        CoreConst::RegExp { pattern, flags } => {
            let value = RuntimeValue::builtin("", "RegExp");
            value.set_field("pattern", RuntimeValue::String(pattern.clone()));
            value.set_field("flags", RuntimeValue::String(flags.clone()));
            value
        }
    }
}

pub(super) fn expect_int(value: &RuntimeValue) -> EvalResult<i64> {
    match value {
        RuntimeValue::Int(value) => Ok(*value),
        other => Err(Signal::Error(EvalError::Trap(format!(
            "expected Int, got {}",
            other.type_name()
        )))),
    }
}

pub(super) fn float_to_int(value: f64) -> EvalResult<i64> {
    if !value.is_finite() {
        return Err(Signal::Error(EvalError::Trap(format!(
            "cannot convert non-finite Float `{value}` to Int"
        ))));
    }
    let truncated = value.trunc();
    if truncated < i64::MIN as f64 || truncated >= 9_223_372_036_854_775_808.0 {
        return Err(Signal::Error(EvalError::Trap(format!(
            "Float `{value}` is out of Int range"
        ))));
    }
    Ok(truncated as i64)
}

pub(super) fn int_from_value(value: &RuntimeValue) -> EvalResult<i64> {
    match value {
        RuntimeValue::Int(value) => Ok(*value),
        RuntimeValue::Float(value) => float_to_int(*value),
        other => Err(Signal::Error(EvalError::Trap(format!(
            "expected a number, got {}",
            other.type_name()
        )))),
    }
}

pub(super) fn int_arg(args: &[RuntimeValue], index: usize, default: i64) -> EvalResult<i64> {
    match args.get(index) {
        None | Some(RuntimeValue::Undefined) => Ok(default),
        Some(value) => int_from_value(value),
    }
}

pub(super) fn required_arg<'a>(
    args: &'a [RuntimeValue],
    index: usize,
    callee: &str,
) -> EvalResult<&'a RuntimeValue> {
    args.get(index).ok_or_else(|| {
        Signal::Error(EvalError::Trap(format!(
            "{callee} expects an argument at position {index}"
        )))
    })
}

pub(super) fn format_int_radix(value: i64, radix: u32) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut magnitude = value.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = (magnitude % u64::from(radix)) as usize;
        digits.push(DIGITS[digit] as char);
        magnitude /= u64::from(radix);
        if magnitude == 0 {
            break;
        }
    }
    if value < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

pub(super) fn shift_amount(value: i64) -> EvalResult<u32> {
    if !(0..64).contains(&value) {
        return Err(Signal::Error(EvalError::Trap(format!(
            "shift amount {value} is out of range"
        ))));
    }
    Ok(value as u32)
}

pub(super) fn int_binary(
    left: &RuntimeValue,
    right: &RuntimeValue,
    op: fn(i64, i64) -> Option<i64>,
    name: &str,
) -> EvalResult<RuntimeValue> {
    let left = expect_int(left)?;
    let right = expect_int(right)?;
    op(left, right)
        .map(RuntimeValue::Int)
        .ok_or_else(|| Signal::Error(EvalError::Trap(format!("integer overflow in {name}"))))
}

pub(super) fn float_binary(
    left: &RuntimeValue,
    right: &RuntimeValue,
    op: fn(f64, f64) -> f64,
) -> EvalResult<RuntimeValue> {
    let left = left
        .as_number()
        .ok_or_else(|| Signal::Error(EvalError::Trap("expected Float operand".to_string())))?;
    let right = right
        .as_number()
        .ok_or_else(|| Signal::Error(EvalError::Trap("expected Float operand".to_string())))?;
    Ok(RuntimeValue::Float(op(left, right)))
}
