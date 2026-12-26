//! Unicode-aware string case conversion, ECMAScript trimming, and
//! well-formed UTF-16 repair.

use super::wtf8::{self, CodeUnit};

/// ECMAScript `WhiteSpace` and `LineTerminator` code points. Note that Rust's
/// `char::is_whitespace` also includes U+0085, which ECMAScript does not trim.
pub fn is_ecmascript_whitespace(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

pub fn to_uppercase(wtf8_bytes: &[u8]) -> Vec<u8> {
    let units = wtf8::decode(wtf8_bytes);
    let mut output = Vec::with_capacity(wtf8_bytes.len());
    for unit in units {
        match unit {
            CodeUnit::Scalar(scalar) => {
                for mapped in scalar.to_uppercase() {
                    output.push(CodeUnit::Scalar(mapped));
                }
            }
            CodeUnit::Surrogate(value) => output.push(CodeUnit::Surrogate(value)),
        }
    }
    wtf8::encode(&output)
}

fn is_cased(scalar: char) -> bool {
    scalar.is_uppercase() || scalar.is_lowercase()
}

// A compact approximation of Unicode Case_Ignorable sufficient for the
// context-sensitive final-sigma rule without shipping large Unicode tables.
fn is_case_ignorable(scalar: char) -> bool {
    if scalar.is_ascii() {
        return matches!(scalar, '\'' | '.' | ':' | '^' | '`');
    }
    if scalar.is_whitespace() || scalar.is_alphanumeric() || is_cased(scalar) {
        return false;
    }
    // Combining marks, format controls, modifier symbols, and mid-letter
    // punctuation are case-ignorable. Pictographs are not.
    !('\u{1F000}'..='\u{1FAFF}').contains(&scalar)
}

fn has_cased_before(units: &[CodeUnit], index: usize) -> bool {
    for unit in units[..index].iter().rev() {
        match *unit {
            CodeUnit::Scalar(scalar) if is_case_ignorable(scalar) => continue,
            CodeUnit::Scalar(scalar) => return is_cased(scalar),
            CodeUnit::Surrogate(_) => return false,
        }
    }
    false
}

fn has_cased_after(units: &[CodeUnit], index: usize) -> bool {
    for unit in &units[index + 1..] {
        match *unit {
            CodeUnit::Scalar(scalar) if is_case_ignorable(scalar) => continue,
            CodeUnit::Scalar(scalar) => return is_cased(scalar),
            CodeUnit::Surrogate(_) => return false,
        }
    }
    false
}

pub fn to_lowercase(wtf8_bytes: &[u8]) -> Vec<u8> {
    let units = wtf8::decode(wtf8_bytes);
    let mut output = Vec::with_capacity(wtf8_bytes.len());
    for (index, unit) in units.iter().copied().enumerate() {
        match unit {
            CodeUnit::Scalar('\u{03A3}') => {
                let final_sigma =
                    has_cased_before(&units, index) && !has_cased_after(&units, index);
                output.push(CodeUnit::Scalar(if final_sigma {
                    '\u{03C2}'
                } else {
                    '\u{03C3}'
                }));
            }
            CodeUnit::Scalar(scalar) => {
                for mapped in scalar.to_lowercase() {
                    output.push(CodeUnit::Scalar(mapped));
                }
            }
            CodeUnit::Surrogate(value) => output.push(CodeUnit::Surrogate(value)),
        }
    }
    wtf8::encode(&output)
}

fn trimmed_units(wtf8_bytes: &[u8], start: bool, end: bool) -> Vec<u8> {
    let units = wtf8::decode(wtf8_bytes);
    let mut first = 0;
    let mut last = units.len();
    if start {
        while first < last
            && matches!(
                units[first],
                CodeUnit::Scalar(scalar) if is_ecmascript_whitespace(scalar)
            )
        {
            first += 1;
        }
    }
    if end {
        while last > first
            && matches!(
                units[last - 1],
                CodeUnit::Scalar(scalar) if is_ecmascript_whitespace(scalar)
            )
        {
            last -= 1;
        }
    }
    wtf8::encode(&units[first..last])
}

pub fn trim(wtf8_bytes: &[u8]) -> Vec<u8> {
    trimmed_units(wtf8_bytes, true, true)
}

pub fn trim_start(wtf8_bytes: &[u8]) -> Vec<u8> {
    trimmed_units(wtf8_bytes, true, false)
}

pub fn trim_end(wtf8_bytes: &[u8]) -> Vec<u8> {
    trimmed_units(wtf8_bytes, false, true)
}

/// Replaces unpaired UTF-16 surrogates with U+FFFD.
pub fn to_well_formed(wtf8_bytes: &[u8]) -> Vec<u8> {
    wtf8::encode_well_formed_utf8(wtf8_bytes)
}

#[cfg(test)]
mod tests;
