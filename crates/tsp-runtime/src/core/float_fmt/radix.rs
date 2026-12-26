use super::{non_finite, push_signed, FloatFormatError};

fn next_up_positive(value: f64) -> f64 {
    if value == f64::INFINITY {
        return f64::INFINITY;
    }
    if value == 0.0 {
        return f64::from_bits(1);
    }
    f64::from_bits(value.to_bits() + 1)
}

fn v8_exponent(value: f64) -> i32 {
    let field = ((value.to_bits() >> 52) & 0x7FF) as i32;
    if field == 0 {
        -1074
    } else {
        field - 1075
    }
}

fn digit_character(value: u32) -> u8 {
    b"0123456789abcdefghijklmnopqrstuvwxyz"[value as usize]
}

fn digit_value(value: u8) -> u32 {
    if value >= b'a' {
        u32::from(value - b'a') + 10
    } else {
        u32::from(value - b'0')
    }
}

/// ECMAScript `Number.prototype.toString(radix)` for bases 2 through 36,
/// following V8's shortest round-tripping radix conversion.
pub fn to_string_radix(value: f64, radix: u32) -> Result<String, FloatFormatError> {
    if !(2..=36).contains(&radix) {
        return Err(FloatFormatError::RadixOutOfRange);
    }
    if let Some(text) = non_finite(value) {
        return Ok(text.to_string());
    }
    if value == 0.0 {
        return Ok("0".to_string());
    }
    let negative = value < 0.0;
    let magnitude = value.abs();
    let mut integer = magnitude.floor();
    let mut fraction = magnitude - integer;
    let radix_float = f64::from(radix);
    let mut delta = 0.5 * (next_up_positive(magnitude) - magnitude);
    delta = delta.max(f64::from_bits(1));
    let mut fraction_digits = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= radix_float;
            delta *= radix_float;
            let digit = fraction as u32;
            fraction_digits.push(digit_character(digit));
            fraction -= f64::from(digit);
            let round_up = fraction > 0.5 || (fraction == 0.5 && digit & 1 == 1);
            if round_up && fraction + delta > 1.0 {
                while let Some(previous) = fraction_digits.pop() {
                    let value = digit_value(previous);
                    if value + 1 < radix {
                        fraction_digits.push(digit_character(value + 1));
                        break;
                    }
                }
                if fraction_digits.is_empty() {
                    integer += 1.0;
                }
                break;
            }
            if fraction < delta {
                break;
            }
        }
    }
    let mut integer_digits = Vec::new();
    while v8_exponent(integer / radix_float) > 0 {
        integer /= radix_float;
        integer_digits.push(b'0');
    }
    loop {
        let remainder = integer % radix_float;
        integer_digits.push(digit_character(remainder as u32));
        integer = (integer - remainder) / radix_float;
        if integer <= 0.0 {
            break;
        }
    }
    integer_digits.reverse();
    let mut output = String::with_capacity(integer_digits.len() + fraction_digits.len() + 2);
    push_signed(&mut output, negative);
    output.push_str(&String::from_utf8_lossy(&integer_digits));
    if !fraction_digits.is_empty() {
        output.push('.');
        output.push_str(&String::from_utf8_lossy(&fraction_digits));
    }
    Ok(output)
}
