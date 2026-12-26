//! UTF-16 string operations matching TSP's primitive `String` methods.
//!
//! Inputs and outputs are canonical WTF-8. Operations work on UTF-16 code
//! units because padding, splitting, and indexing are specified in those
//! units, including when a result ends with a lone surrogate.

use super::unicode_normalization_data as data;
use super::wtf8::{self, CodeUnit};

mod utf16;
pub use utf16::{utf16_code_unit_at, utf16_index_of, utf16_len, utf16_slice, utf16_to_wtf8};

pub const REPEAT_BYTE_LIMIT: usize = 64 * 1024 * 1024;
pub const NORMALIZE_NFC: u32 = 0;
pub const NORMALIZE_NFD: u32 = 1;
pub const NORMALIZE_NFKC: u32 = 2;
pub const NORMALIZE_NFKD: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StringError {
    TooLarge,
    InvalidNormalization,
}

fn units(bytes: &[u8]) -> Vec<u16> {
    wtf8::to_utf16(&wtf8::decode(bytes))
}

fn bytes(units: &[u16]) -> Vec<u8> {
    utf16_to_wtf8(units)
}

pub fn compare(left: &[u8], right: &[u8]) -> std::cmp::Ordering {
    units(left).cmp(&units(right))
}

pub fn repeat(value: &[u8], count: i64) -> Result<Vec<u8>, StringError> {
    let count = usize::try_from(count).map_err(|_| StringError::TooLarge)?;
    let total = value
        .len()
        .checked_mul(count)
        .filter(|total| *total <= REPEAT_BYTE_LIMIT)
        .ok_or(StringError::TooLarge)?;
    if total == 0 {
        return Ok(Vec::new());
    }
    let mut output = Vec::with_capacity(total);
    for _ in 0..count {
        output.extend_from_slice(value);
    }
    Ok(output)
}

pub fn pad(value: &[u8], fill: &[u8], target: i64, at_start: bool) -> Result<Vec<u8>, StringError> {
    let existing = units(value);
    let target = usize::try_from(target).unwrap_or(0);
    if target <= existing.len() {
        return Ok(value.to_vec());
    }
    let fill = units(fill);
    if fill.is_empty() {
        return Ok(value.to_vec());
    }
    let needed = target - existing.len();
    if needed > REPEAT_BYTE_LIMIT {
        return Err(StringError::TooLarge);
    }
    let mut padding = Vec::with_capacity(needed);
    while padding.len() < needed {
        padding.push(fill[padding.len() % fill.len()]);
    }
    padding.truncate(needed);
    let encoded = bytes(&padding);
    if encoded.len() > REPEAT_BYTE_LIMIT {
        return Err(StringError::TooLarge);
    }
    let mut output = Vec::with_capacity(existing.len() * 3 + encoded.len());
    if at_start {
        output.extend_from_slice(&encoded);
        output.extend_from_slice(value);
    } else {
        output.extend_from_slice(value);
        output.extend_from_slice(&encoded);
    }
    Ok(output)
}

fn find(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| offset + from)
}

/// Splits at literal separators. `limit < 0` means no explicit limit.
pub fn split(value: &[u8], separator: Option<&[u8]>, limit: i64) -> Vec<Vec<u8>> {
    if limit == 0 {
        return Vec::new();
    }
    let limit = if limit < 0 {
        usize::MAX
    } else {
        usize::try_from(limit).unwrap_or(usize::MAX)
    };
    let value_units = units(value);
    let Some(separator) = separator else {
        return vec![bytes(&value_units)];
    };
    let separator = units(separator);
    let mut parts = Vec::new();
    if separator.is_empty() {
        for unit in value_units.into_iter().take(limit) {
            parts.push(bytes(&[unit]));
        }
        return parts;
    }
    let mut start = 0;
    while parts.len() + 1 < limit {
        let Some(offset) = find(&value_units, &separator, start) else {
            parts.push(bytes(&value_units[start..]));
            return parts;
        };
        parts.push(bytes(&value_units[start..offset]));
        start = offset + separator.len();
    }
    if parts.len() < limit {
        let end = find(&value_units, &separator, start).unwrap_or(value_units.len());
        parts.push(bytes(&value_units[start..end]));
    }
    parts
}

fn append_replacement(
    output: &mut Vec<u16>,
    replacement: &[u16],
    source: &[u16],
    start: usize,
    end: usize,
) {
    let mut index = 0;
    while index < replacement.len() {
        if replacement[index] != b'$' as u16 || index + 1 == replacement.len() {
            output.push(replacement[index]);
            index += 1;
            continue;
        }
        match replacement[index + 1] {
            unit if unit == b'$' as u16 => {
                output.push(unit);
                index += 2;
            }
            unit if unit == b'&' as u16 => {
                output.extend_from_slice(&source[start..end]);
                index += 2;
            }
            unit if unit == b'`' as u16 => {
                output.extend_from_slice(&source[..start]);
                index += 2;
            }
            unit if unit == b'\'' as u16 => {
                output.extend_from_slice(&source[end..]);
                index += 2;
            }
            _ => {
                output.push(b'$' as u16);
                index += 1;
            }
        }
    }
}

pub fn replace_all(
    value: &[u8],
    search: &[u8],
    replacement: &[u8],
    all: bool,
) -> Result<Vec<u8>, StringError> {
    let source = units(value);
    let search = units(search);
    let replacement = units(replacement);
    let Some(mut offset) = find(&source, &search, 0) else {
        return Ok(value.to_vec());
    };
    if all && search.is_empty() {
        let mut output = Vec::with_capacity(source.len());
        for position in 0..=source.len() {
            append_replacement(&mut output, &replacement, &source, position, position);
            if position < source.len() {
                output.push(source[position]);
            }
        }
        let result = bytes(&output);
        if result.len() > REPEAT_BYTE_LIMIT {
            return Err(StringError::TooLarge);
        }
        return Ok(result);
    }
    let mut output = Vec::with_capacity(source.len());
    let mut copied = 0;
    loop {
        output.extend_from_slice(&source[copied..offset]);
        append_replacement(
            &mut output,
            &replacement,
            &source,
            offset,
            offset + search.len(),
        );
        copied = offset + search.len();
        if !all {
            break;
        }
        let Some(next) = find(&source, &search, copied) else {
            break;
        };
        offset = next;
    }
    output.extend_from_slice(&source[copied..]);
    let result = bytes(&output);
    if result.len() > REPEAT_BYTE_LIMIT {
        return Err(StringError::TooLarge);
    }
    Ok(result)
}

fn combining_class(scalar: u32) -> u8 {
    data::COMBINING_CLASSES
        .binary_search_by_key(&scalar, |(cp, _)| *cp)
        .map(|index| data::COMBINING_CLASSES[index].1)
        .unwrap_or(0)
}

fn hangul_decompose(scalar: u32) -> Option<Vec<u32>> {
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const L_COUNT: u32 = 19;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;
    if !(S_BASE..S_BASE + S_COUNT).contains(&scalar) {
        return None;
    }
    let index = scalar - S_BASE;
    let leading = L_BASE + index / N_COUNT;
    let vowel = V_BASE + (index % N_COUNT) / T_COUNT;
    let trailing = T_BASE + index % T_COUNT;
    let mut result = vec![leading, vowel];
    if !index.is_multiple_of(T_COUNT) {
        result.push(trailing);
    }
    Some(result)
}

fn decompose_into(scalar: u32, compatibility: bool, output: &mut Vec<u32>, depth: u8) {
    if depth > 32 {
        output.push(scalar);
        return;
    }
    if let Some(hangul) = hangul_decompose(scalar) {
        output.extend(hangul);
        return;
    }
    if let Ok(index) = data::DECOMP_KEYS.binary_search_by_key(&scalar, |(cp, ..)| *cp) {
        let (_, offset, length, is_compatibility) = data::DECOMP_KEYS[index];
        if !is_compatibility || compatibility {
            for &part in &data::DECOMP_VALUES[offset as usize..offset as usize + length as usize] {
                decompose_into(part, compatibility, output, depth + 1);
            }
            return;
        }
    }
    output.push(scalar);
}

fn canonical_order(scalars: &mut [u32]) {
    let mut index = 1;
    while index < scalars.len() {
        let class = combining_class(scalars[index]);
        if class == 0 {
            index += 1;
            continue;
        }
        let mut insertion = index;
        while insertion > 0 {
            let previous = combining_class(scalars[insertion - 1]);
            if previous <= class || previous == 0 {
                break;
            }
            scalars.swap(insertion - 1, insertion);
            insertion -= 1;
        }
        index += 1;
    }
}

fn compose_pair(first: u32, second: u32) -> Option<u32> {
    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const L_COUNT: u32 = 19;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;
    if (L_BASE..L_BASE + L_COUNT).contains(&first) && (V_BASE..V_BASE + V_COUNT).contains(&second) {
        return Some(S_BASE + (first - L_BASE) * N_COUNT + (second - V_BASE) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&first)
        && (first - S_BASE).is_multiple_of(T_COUNT)
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&second)
    {
        return Some(first + (second - T_BASE));
    }
    data::COMPOSITIONS
        .binary_search_by_key(&(first, second), |&(a, b, _)| (a, b))
        .ok()
        .map(|index| data::COMPOSITIONS[index].2)
}

fn compose(scalars: &[u32]) -> Vec<u32> {
    let mut output: Vec<u32> = Vec::with_capacity(scalars.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;
    for &scalar in scalars {
        let class = combining_class(scalar);
        let composed = starter.and_then(|index| {
            if last_class != 0 && last_class >= class {
                return None;
            }
            compose_pair(output[index], scalar).map(|value| {
                output[index] = value;
                index
            })
        });
        if let Some(index) = composed {
            starter = Some(index);
            continue;
        }
        if class == 0 {
            starter = Some(output.len());
            last_class = 0;
        } else {
            last_class = class;
        }
        output.push(scalar);
    }
    output
}

pub fn normalize(value: &[u8], form: u32) -> Result<Vec<u8>, StringError> {
    if form > NORMALIZE_NFKD {
        return Err(StringError::InvalidNormalization);
    }
    let compatibility = matches!(form, NORMALIZE_NFKC | NORMALIZE_NFKD);
    let composing = matches!(form, NORMALIZE_NFC | NORMALIZE_NFKC);
    let mut scalars = Vec::new();
    for unit in wtf8::decode(value) {
        match unit {
            CodeUnit::Scalar(scalar) => {
                decompose_into(scalar as u32, compatibility, &mut scalars, 0)
            }
            CodeUnit::Surrogate(value) => scalars.push(0xE0000 + u32::from(value)),
        }
    }
    canonical_order(&mut scalars);
    if composing {
        scalars = compose(&scalars);
    }
    let mut output = Vec::new();
    for scalar in scalars {
        let unit = if (0xE0000..0xE1000).contains(&scalar) {
            CodeUnit::Surrogate((scalar - 0xE0000) as u16)
        } else {
            CodeUnit::Scalar(char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER))
        };
        let utf16 = wtf8::to_utf16(&[unit]);
        output.extend(bytes(&utf16));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_in_utf16_units_and_can_split_surrogates() {
        let padded = pad("a".as_bytes(), "😀".as_bytes(), 2, true).unwrap();
        assert_eq!(padded, [0xED, 0xA0, 0xBD, b'a']);
    }

    #[test]
    fn normalizes_canonical_and_compatibility_forms() {
        assert_eq!(
            normalize("e\u{301}".as_bytes(), NORMALIZE_NFC).unwrap(),
            "é".as_bytes()
        );
        assert_eq!(
            normalize("é".as_bytes(), NORMALIZE_NFD).unwrap(),
            "e\u{301}".as_bytes()
        );
        assert_eq!(
            normalize("①".as_bytes(), NORMALIZE_NFKC).unwrap(),
            "1".as_bytes()
        );
    }
}
