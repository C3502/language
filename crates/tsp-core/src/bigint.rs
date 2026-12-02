use crate::ast::BinaryOperator;
pub(crate) use num_bigint::BigInt;
use num_traits::{FromPrimitive, One, Signed, ToPrimitive, Zero};

const BIT_BUDGET: u64 = 65_536;
pub(crate) const BUDGET_ERROR: &str = "compile-time BigInt size budget exceeded (65536 bits)";
const INVALID_STRING: &str = "BigInt conversion requires an integer String";
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) fn bounded(value: BigInt) -> Result<BigInt> {
    if value.bits() > BIT_BUDGET {
        Err(BUDGET_ERROR)
    } else {
        Ok(value)
    }
}

pub(crate) fn literal(text: &str) -> Result<BigInt> {
    parse(text.strip_suffix('n').unwrap_or(text), true)
}

pub(crate) fn from_string(text: &str) -> Result<BigInt> {
    let text = text.trim_matches(|ch: char| {
        matches!(ch, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
    });
    if text.is_empty() {
        return Ok(BigInt::zero());
    }
    parse(text, false)
}

fn parse(text: &str, literal: bool) -> Result<BigInt> {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (radix, digits) = match unsigned.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &unsigned[2..]),
        [b'0', b'o' | b'O', ..] => (8, &unsigned[2..]),
        [b'0', b'b' | b'B', ..] => (2, &unsigned[2..]),
        _ => (10, unsigned),
    };
    if digits.is_empty() || (!literal && radix != 10 && unsigned != text) {
        return Err(INVALID_STRING);
    }
    let max_digits = match radix {
        2 => BIT_BUDGET,
        8 => BIT_BUDGET.div_ceil(3),
        16 => BIT_BUDGET.div_ceil(4),
        _ => BIT_BUDGET * 30103 / 100000 + 1,
    };
    let mut significant = Vec::new();
    for byte in digits.bytes() {
        if literal && byte == b'_' {
            continue;
        }
        if !char::from(byte).is_digit(radix) {
            return Err(INVALID_STRING);
        }
        if significant.is_empty() && byte == b'0' {
            continue;
        }
        if significant.len() as u64 == max_digits {
            return Err(BUDGET_ERROR);
        }
        significant.push(byte);
    }
    if significant.is_empty() {
        return Ok(BigInt::zero());
    }
    let value = BigInt::parse_bytes(&significant, radix).ok_or(INVALID_STRING)?;
    bounded(if text.starts_with('-') { -value } else { value })
}

pub(crate) fn from_number(value: f64) -> Result<BigInt> {
    if value.fract() == 0.0 {
        if let Some(integer) = BigInt::from_f64(value) {
            return Ok(integer);
        }
    }
    Err("BigInt conversion requires a finite integral Number")
}

pub(crate) fn to_number(value: &BigInt) -> Result<f64> {
    value
        .to_f64()
        .filter(|number| number.is_finite())
        .ok_or("BigInt conversion produced a non-finite Number")
}

pub(crate) fn arithmetic(
    operator: BinaryOperator,
    left: &BigInt,
    right: &BigInt,
) -> Result<BigInt> {
    use BinaryOperator::*;
    bounded(match operator {
        Add => left + right,
        Subtract => left - right,
        Multiply => {
            if !left.is_zero() && !right.is_zero() && left.bits() + right.bits() - 1 > BIT_BUDGET {
                return Err(BUDGET_ERROR);
            }
            left * right
        }
        Divide | Remainder if right.is_zero() => return Err("BigInt cannot divide by zero"),
        Divide => left / right,
        Remainder => left % right,
        Exponent if right.is_negative() => return Err("BigInt exponent must be non-negative"),
        Exponent if right.is_zero() => BigInt::one(),
        Exponent if left.bits() <= 1 => {
            if left.is_negative() && !right.bit(0) {
                BigInt::one()
            } else {
                left.clone()
            }
        }
        Exponent => {
            let exponent = right.to_u32().ok_or(BUDGET_ERROR)?;
            if u64::from(exponent) * (left.bits() - 1) >= BIT_BUDGET {
                return Err(BUDGET_ERROR);
            }
            left.pow(exponent)
        }
        ShiftLeft | ShiftRight if left.is_zero() => BigInt::zero(),
        ShiftLeft | ShiftRight => {
            let grows = (operator == ShiftLeft) != right.is_negative();
            let count = right.magnitude().to_u64();
            if grows {
                let count = count
                    .filter(|bits| *bits <= BIT_BUDGET - left.bits())
                    .ok_or(BUDGET_ERROR)?;
                left << count
            } else {
                left >> count.unwrap_or(u64::MAX).min(left.bits())
            }
        }
        UnsignedShiftRight => return Err("BigInt values do not support unsigned right shift"),
        BitwiseAnd => left & right,
        BitwiseOr => left | right,
        BitwiseXor => left ^ right,
        _ => return Err("unsupported BigInt arithmetic operator"),
    })
}
