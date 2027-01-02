//! Strict TSP numeric text parsing with ECMAScript whitespace trimming.

use super::unicode::is_ecmascript_whitespace;
use super::wtf8::{self, CodeUnit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    InvalidRadix,
    Empty,
    MissingDigits,
    InvalidDigit(char),
    InvalidText,
    Overflow,
}

impl ParseError {
    /// Formats this error exactly like the JavaScript runtime's stdlib for
    /// `Int.parse`-style conversions, where `label` is the fully qualified
    /// callable name (for example `Int.parse` or `Int.Int8.parse`).
    pub fn message(self, label: &str) -> String {
        match self {
            ParseError::Empty => format!("{label}: empty string"),
            ParseError::MissingDigits => format!("{label}: missing digits"),
            ParseError::InvalidDigit(character) => {
                format!("{label}: invalid digit \"{character}\"")
            }
            ParseError::Overflow => format!("{label}: value out of range"),
            ParseError::InvalidRadix | ParseError::InvalidText => {
                format!("{label}: invalid text")
            }
        }
    }
}

fn trimmed(bytes: &[u8]) -> Option<Vec<char>> {
    let units = wtf8::decode(bytes);
    let mut start = 0;
    let mut end = units.len();
    while start < end {
        match units[start] {
            CodeUnit::Scalar(ch) if is_ecmascript_whitespace(ch) => start += 1,
            _ => break,
        }
    }
    while end > start {
        match units[end - 1] {
            CodeUnit::Scalar(ch) if is_ecmascript_whitespace(ch) => end -= 1,
            _ => break,
        }
    }
    let mut chars = Vec::new();
    for unit in &units[start..end] {
        match unit {
            CodeUnit::Scalar(ch) => chars.push(*ch),
            CodeUnit::Surrogate(_) => return None,
        }
    }
    Some(chars)
}

fn digit(character: char) -> Option<u32> {
    match character {
        '0'..='9' => Some(character as u32 - '0' as u32),
        'a'..='z' => Some(character as u32 - 'a' as u32 + 10),
        'A'..='Z' => Some(character as u32 - 'A' as u32 + 10),
        _ => None,
    }
}

pub fn int(text: &[u8], radix: i64) -> Result<i64, ParseError> {
    if !(2..=36).contains(&radix) {
        return Err(ParseError::InvalidRadix);
    }
    let chars = trimmed(text).ok_or(ParseError::InvalidText)?;
    if chars.is_empty() {
        return Err(ParseError::Empty);
    }
    let (negative, digits) = match chars[0] {
        '-' => (true, &chars[1..]),
        '+' => (false, &chars[1..]),
        _ => (false, &chars[..]),
    };
    if digits.is_empty() {
        return Err(ParseError::MissingDigits);
    }
    let radix = radix as u32;
    let limit = if negative {
        (i64::MAX as u128) + 1
    } else {
        i64::MAX as u128
    };
    let mut value = 0u128;
    for &character in digits {
        let Some(part) = digit(character).filter(|part| *part < radix) else {
            return Err(ParseError::InvalidDigit(character));
        };
        value = value
            .checked_mul(radix as u128)
            .and_then(|value| value.checked_add(part as u128))
            .filter(|value| *value <= limit)
            .ok_or(ParseError::Overflow)?;
    }
    if negative {
        if value == (i64::MAX as u128) + 1 {
            Ok(i64::MIN)
        } else {
            Ok(-(value as i64))
        }
    } else {
        Ok(value as i64)
    }
}

pub fn float(text: &[u8]) -> Result<f64, ParseError> {
    let chars = trimmed(text).ok_or(ParseError::InvalidText)?;
    if chars.is_empty() {
        return Err(ParseError::Empty);
    }
    let mut index = 0;
    if matches!(chars[index], '+' | '-') {
        index += 1;
    }
    let integer_start = index;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
    }
    let integer_digits = index - integer_start;
    let mut fraction_digits = 0;
    if index < chars.len() && chars[index] == '.' {
        index += 1;
        let fraction_start = index;
        while index < chars.len() && chars[index].is_ascii_digit() {
            index += 1;
        }
        fraction_digits = index - fraction_start;
    }
    if integer_digits == 0 && fraction_digits == 0 {
        return Err(ParseError::InvalidText);
    }
    if index < chars.len() && matches!(chars[index], 'e' | 'E') {
        index += 1;
        if index < chars.len() && matches!(chars[index], '+' | '-') {
            index += 1;
        }
        let exponent_start = index;
        while index < chars.len() && chars[index].is_ascii_digit() {
            index += 1;
        }
        if exponent_start == index {
            return Err(ParseError::InvalidText);
        }
    }
    if index != chars.len() {
        return Err(ParseError::InvalidText);
    }
    chars
        .iter()
        .collect::<String>()
        .parse::<f64>()
        .map_err(|_| ParseError::InvalidText)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_integer_and_float_edges() {
        assert_eq!(int(b" 0x10 ", 10), Err(ParseError::InvalidDigit('x')));
        assert_eq!(int(b" 0x10 ", 16), Err(ParseError::InvalidDigit('x')));
        assert_eq!(int("\u{a0}ff\u{a0}".as_bytes(), 16), Ok(255));
        assert_eq!(float(b"inf"), Err(ParseError::InvalidText));
        assert_eq!(float(b"nan"), Err(ParseError::InvalidText));
        assert!(float(b"1e400").unwrap().is_infinite());
        assert_eq!(float(b"1e-400").unwrap(), 0.0);
    }
}
