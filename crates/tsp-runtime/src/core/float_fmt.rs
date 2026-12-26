//! ECMAScript-compatible `Float` formatting.

use std::fmt;

use super::bigint::BigUint;

mod radix;

pub const MIN_VALUE: f64 = f64::from_bits(1);
const MAX_FRACTION_DIGITS: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatFormatError {
    RadixOutOfRange,
    DigitsOutOfRange,
    PrecisionOutOfRange,
}

impl fmt::Display for FloatFormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RadixOutOfRange => "radix is out of range 2..36",
            Self::DigitsOutOfRange => "fraction digits are out of range 0..100",
            Self::PrecisionOutOfRange => "precision is out of range 1..100",
        })
    }
}

impl std::error::Error for FloatFormatError {}

fn non_finite(value: f64) -> Option<&'static str> {
    if value.is_nan() {
        Some("NaN")
    } else if value == f64::INFINITY {
        Some("Infinity")
    } else if value == f64::NEG_INFINITY {
        Some("-Infinity")
    } else {
        None
    }
}

fn shortest_digits(value: f64) -> (Vec<u8>, i32) {
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits = mantissa
        .bytes()
        .filter(|byte| *byte != b'.')
        .collect::<Vec<_>>();
    (digits, exponent.parse::<i32>().unwrap_or(0))
}

fn append_exponent(output: &mut String, exponent: i32) {
    output.push('e');
    if exponent < 0 {
        output.push('-');
        output.push_str(&exponent.unsigned_abs().to_string());
    } else {
        output.push('+');
        output.push_str(&exponent.to_string());
    }
}

fn format_shortest_decimal(value: f64) -> String {
    if let Some(text) = non_finite(value) {
        return text.to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let negative = value < 0.0;
    let (digits, exponent) = shortest_digits(value.abs());
    let count = digits.len() as i32;
    let point = exponent + 1;
    let mut output = String::with_capacity(digits.len() + 16);
    if negative {
        output.push('-');
    }
    if count <= point && point <= 21 {
        output.push_str(&String::from_utf8_lossy(&digits));
        output.extend(std::iter::repeat_n('0', (point - count) as usize));
    } else if 0 < point && point <= 21 {
        let split = point as usize;
        output.push_str(&String::from_utf8_lossy(&digits[..split]));
        output.push('.');
        output.push_str(&String::from_utf8_lossy(&digits[split..]));
    } else if -6 < point && point <= 0 {
        output.push_str("0.");
        output.extend(std::iter::repeat_n('0', (-point) as usize));
        output.push_str(&String::from_utf8_lossy(&digits));
    } else {
        output.push(char::from(digits[0]));
        if digits.len() > 1 {
            output.push('.');
            output.push_str(&String::from_utf8_lossy(&digits[1..]));
        }
        append_exponent(&mut output, point - 1);
    }
    output
}

/// ECMAScript `Number::toString` in radix 10.
pub fn to_string(value: f64) -> String {
    format_shortest_decimal(value)
}

struct ExactDecimal {
    digits: Vec<u8>,
    point: i32,
}

fn exact_decimal(value: f64) -> ExactDecimal {
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32;
    let fraction = bits & 0x000F_FFFF_FFFF_FFFF;
    let (mantissa, binary_exponent) = if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | 0x0010_0000_0000_0000, exponent - 1075)
    };
    let mut integer = BigUint::from_u64(mantissa);
    let scale = if binary_exponent >= 0 {
        integer.mul_power(2, binary_exponent as u32);
        0u32
    } else {
        let scale = (-binary_exponent) as u32;
        integer.mul_power(5, scale);
        scale
    };
    let digits = integer.to_decimal_digits();
    ExactDecimal {
        point: digits.len() as i32 - scale as i32,
        digits,
    }
}

struct Rounded {
    digits: Vec<u8>,
    point: i32,
}

fn increment_prefix(prefix: &mut [u8]) -> bool {
    for digit in prefix.iter_mut().rev() {
        if *digit < b'9' {
            *digit += 1;
            return false;
        }
        *digit = b'0';
    }
    true
}

fn round_significant(exact: &ExactDecimal, precision: usize) -> Rounded {
    if exact.digits.len() <= precision {
        let mut digits = exact.digits.clone();
        digits.resize(precision, b'0');
        return Rounded {
            digits,
            point: exact.point,
        };
    }
    let mut digits = exact.digits[..precision].to_vec();
    let mut point = exact.point;
    if exact.digits[precision] >= b'5' && increment_prefix(&mut digits) {
        digits = vec![b'0'; precision];
        digits[0] = b'1';
        point += 1;
    }
    Rounded { digits, point }
}

fn push_signed(output: &mut String, negative: bool) {
    if negative {
        output.push('-');
    }
}

fn format_fixed_coefficient(coefficient: &[u8], fraction_digits: usize, negative: bool) -> String {
    let mut output = String::with_capacity(coefficient.len() + fraction_digits + 3);
    push_signed(&mut output, negative);
    if fraction_digits == 0 {
        output.push_str(&String::from_utf8_lossy(coefficient));
        return output;
    }
    if coefficient.len() > fraction_digits {
        let split = coefficient.len() - fraction_digits;
        output.push_str(&String::from_utf8_lossy(&coefficient[..split]));
        output.push('.');
        output.push_str(&String::from_utf8_lossy(&coefficient[split..]));
    } else {
        output.push_str("0.");
        output.extend(std::iter::repeat_n(
            '0',
            fraction_digits - coefficient.len(),
        ));
        output.push_str(&String::from_utf8_lossy(coefficient));
    }
    output
}

pub fn to_fixed(value: f64, fraction_digits: u32) -> Result<String, FloatFormatError> {
    if fraction_digits > MAX_FRACTION_DIGITS {
        return Err(FloatFormatError::DigitsOutOfRange);
    }
    if let Some(text) = non_finite(value) {
        return Ok(text.to_string());
    }
    let magnitude = value.abs();
    if magnitude >= 1e21 {
        return Ok(to_string(value));
    }
    let fraction_digits = fraction_digits as usize;
    if value == 0.0 {
        return Ok(format_fixed_coefficient(
            b"0",
            fraction_digits,
            value.is_sign_negative() && value != 0.0,
        ));
    }
    let negative = value < 0.0;
    let exact = exact_decimal(magnitude);
    let keep = exact.point + fraction_digits as i32;
    let coefficient = if keep < 0 {
        b"0".to_vec()
    } else if keep == 0 {
        if exact.digits.first().copied().unwrap_or(b'0') >= b'5' {
            b"1".to_vec()
        } else {
            b"0".to_vec()
        }
    } else {
        let keep = keep as usize;
        if exact.digits.len() <= keep {
            let mut digits = exact.digits;
            digits.resize(keep, b'0');
            digits
        } else {
            let mut digits = exact.digits[..keep].to_vec();
            if exact.digits[keep] >= b'5' && increment_prefix(&mut digits) {
                digits.insert(0, b'1');
            }
            digits
        }
    };
    Ok(format_fixed_coefficient(
        &coefficient,
        fraction_digits,
        negative,
    ))
}

fn exponential_from_digits(digits: &[u8], point: i32, negative: bool) -> String {
    let mut output = String::with_capacity(digits.len() + 16);
    push_signed(&mut output, negative);
    output.push(char::from(digits[0]));
    if digits.len() > 1 {
        output.push('.');
        output.push_str(&String::from_utf8_lossy(&digits[1..]));
    }
    append_exponent(&mut output, point - 1);
    output
}

pub fn to_exponential(
    value: f64,
    fraction_digits: Option<u32>,
) -> Result<String, FloatFormatError> {
    if fraction_digits.is_some_and(|digits| digits > MAX_FRACTION_DIGITS) {
        return Err(FloatFormatError::DigitsOutOfRange);
    }
    if let Some(text) = non_finite(value) {
        return Ok(text.to_string());
    }
    if value == 0.0 {
        let mut output = String::from("0");
        if let Some(digits) = fraction_digits {
            if digits > 0 {
                output.push('.');
                output.extend(std::iter::repeat_n('0', digits as usize));
            }
        }
        output.push_str("e+0");
        return Ok(output);
    }
    let negative = value < 0.0;
    let magnitude = value.abs();
    if let Some(digits) = fraction_digits {
        let rounded = round_significant(&exact_decimal(magnitude), digits as usize + 1);
        return Ok(exponential_from_digits(
            &rounded.digits,
            rounded.point,
            negative,
        ));
    }
    let (digits, exponent) = shortest_digits(magnitude);
    let mut output = String::with_capacity(digits.len() + 16);
    push_signed(&mut output, negative);
    output.push(char::from(digits[0]));
    if digits.len() > 1 {
        output.push('.');
        output.push_str(&String::from_utf8_lossy(&digits[1..]));
    }
    append_exponent(&mut output, exponent);
    Ok(output)
}

pub fn to_precision(value: f64, precision: Option<u32>) -> Result<String, FloatFormatError> {
    if precision.is_some_and(|digits| !(1..=MAX_FRACTION_DIGITS).contains(&digits)) {
        return Err(FloatFormatError::PrecisionOutOfRange);
    }
    let Some(precision) = precision else {
        return Ok(to_string(value));
    };
    if let Some(text) = non_finite(value) {
        return Ok(text.to_string());
    }
    let precision = precision as usize;
    if value == 0.0 {
        let mut output = String::from("0");
        if precision > 1 {
            output.push('.');
            output.extend(std::iter::repeat_n('0', precision - 1));
        }
        return Ok(output);
    }
    let negative = value < 0.0;
    let rounded = round_significant(&exact_decimal(value.abs()), precision);
    let exponent = rounded.point - 1;
    if exponent < -6 || exponent >= precision as i32 {
        return Ok(exponential_from_digits(
            &rounded.digits,
            rounded.point,
            negative,
        ));
    }
    let mut output = String::with_capacity(precision + 16);
    push_signed(&mut output, negative);
    if rounded.point <= 0 {
        output.push_str("0.");
        output.extend(std::iter::repeat_n('0', (-rounded.point) as usize));
        output.push_str(&String::from_utf8_lossy(&rounded.digits));
    } else {
        let split = rounded.point as usize;
        output.push_str(&String::from_utf8_lossy(&rounded.digits[..split]));
        if split < precision {
            output.push('.');
            output.push_str(&String::from_utf8_lossy(&rounded.digits[split..]));
        }
    }
    Ok(output)
}

pub use radix::to_string_radix;

#[cfg(test)]
mod tests;
