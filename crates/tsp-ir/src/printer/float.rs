//! ECMAScript-compatible shortest decimal formatting for Core IR dumps.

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

pub(super) fn format_float(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e16 {
        format!("{value:.1}")
    } else {
        format_shortest_decimal(value)
    }
}
