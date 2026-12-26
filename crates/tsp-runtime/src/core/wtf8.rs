//! Internal canonical WTF-8 helpers used by string runtime operations.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeUnit {
    Scalar(char),
    Surrogate(u16),
}

fn continuation(byte: u8) -> bool {
    (byte & 0xC0) == 0x80
}

pub(crate) fn decode(bytes: &[u8]) -> Vec<CodeUnit> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let first = bytes[index];
        let decoded = match first {
            0x00..=0x7F => Some((1, u32::from(first))),
            0xC2..=0xDF if index + 1 < bytes.len() && continuation(bytes[index + 1]) => {
                let value = (u32::from(first & 0x1F) << 6) | u32::from(bytes[index + 1] & 0x3F);
                Some((2, value))
            }
            0xE0..=0xEF if index + 2 < bytes.len() => {
                let second = bytes[index + 1];
                let third = bytes[index + 2];
                let second_valid = match first {
                    0xE0 => (0xA0..=0xBF).contains(&second),
                    0xED => (0x80..=0xBF).contains(&second),
                    _ => continuation(second),
                };
                (second_valid && continuation(third)).then(|| {
                    let value = (u32::from(first & 0x0F) << 12)
                        | (u32::from(second & 0x3F) << 6)
                        | u32::from(third & 0x3F);
                    (3, value)
                })
            }
            0xF0..=0xF4 if index + 3 < bytes.len() => {
                let second = bytes[index + 1];
                let third = bytes[index + 2];
                let fourth = bytes[index + 3];
                let second_valid = match first {
                    0xF0 => (0x90..=0xBF).contains(&second),
                    0xF4 => (0x80..=0x8F).contains(&second),
                    _ => continuation(second),
                };
                (second_valid && continuation(third) && continuation(fourth)).then(|| {
                    let value = (u32::from(first & 0x07) << 18)
                        | (u32::from(second & 0x3F) << 12)
                        | (u32::from(third & 0x3F) << 6)
                        | u32::from(fourth & 0x3F);
                    (4, value)
                })
            }
            _ => None,
        };
        match decoded {
            Some((length, value)) => {
                if (0xD800..=0xDFFF).contains(&value) {
                    units.push(CodeUnit::Surrogate(value as u16));
                } else {
                    units.push(CodeUnit::Scalar(
                        char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER),
                    ));
                }
                index += length;
            }
            None => {
                units.push(CodeUnit::Scalar(char::REPLACEMENT_CHARACTER));
                index += 1;
            }
        }
    }
    units
}

fn push_unit(bytes: &mut Vec<u8>, unit: CodeUnit) {
    match unit {
        CodeUnit::Scalar(scalar) => {
            let mut buffer = [0u8; 4];
            bytes.extend_from_slice(scalar.encode_utf8(&mut buffer).as_bytes());
        }
        CodeUnit::Surrogate(value) => {
            bytes.push(0xE0 | ((value >> 12) as u8));
            bytes.push(0x80 | (((value >> 6) & 0x3F) as u8));
            bytes.push(0x80 | ((value & 0x3F) as u8));
        }
    }
}

pub(crate) fn encode(units: &[CodeUnit]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(units.len());
    for unit in units {
        push_unit(&mut bytes, *unit);
    }
    bytes
}

pub(crate) fn to_utf16(units: &[CodeUnit]) -> Vec<u16> {
    let mut utf16 = Vec::with_capacity(units.len());
    for unit in units {
        match *unit {
            CodeUnit::Scalar(scalar) => {
                let mut buffer = [0u16; 2];
                utf16.extend_from_slice(scalar.encode_utf16(&mut buffer));
            }
            CodeUnit::Surrogate(value) => utf16.push(value),
        }
    }
    utf16
}

pub(crate) fn from_utf16(units: &[u16]) -> Vec<CodeUnit> {
    let mut output = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..=0xDBFF).contains(&unit) && index + 1 < units.len() {
            let low = units[index + 1];
            if (0xDC00..=0xDFFF).contains(&low) {
                let value = 0x10000 + ((u32::from(unit - 0xD800) << 10) | u32::from(low - 0xDC00));
                if let Some(scalar) = char::from_u32(value) {
                    output.push(CodeUnit::Scalar(scalar));
                    index += 2;
                    continue;
                }
            }
        }
        output.push(if (0xD800..=0xDFFF).contains(&unit) {
            CodeUnit::Surrogate(unit)
        } else {
            CodeUnit::Scalar(char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER))
        });
        index += 1;
    }
    output
}

/// Encodes canonical WTF-8 as UTF-8, replacing lone surrogates with U+FFFD.
pub(crate) fn encode_utf8_replacing_surrogates(bytes: &[u8]) -> Vec<u8> {
    let units = decode(bytes);
    let mut utf8 = Vec::with_capacity(bytes.len());
    for unit in units {
        let scalar = match unit {
            CodeUnit::Scalar(scalar) => scalar,
            CodeUnit::Surrogate(_) => char::REPLACEMENT_CHARACTER,
        };
        let mut buffer = [0u8; 4];
        utf8.extend_from_slice(scalar.encode_utf8(&mut buffer).as_bytes());
    }
    utf8
}

/// Applies the ECMAScript `String.prototype.toWellFormed` UTF-16 repair.
pub(crate) fn encode_well_formed_utf8(bytes: &[u8]) -> Vec<u8> {
    let utf16 = to_utf16(&decode(bytes));
    let repaired = from_utf16(&utf16);
    let mut output = Vec::with_capacity(bytes.len());
    for unit in repaired {
        push_unit(
            &mut output,
            match unit {
                CodeUnit::Surrogate(_) => CodeUnit::Scalar(char::REPLACEMENT_CHARACTER),
                CodeUnit::Scalar(scalar) => CodeUnit::Scalar(scalar),
            },
        );
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_wtf8_round_trips_surrogates_and_non_bmp_scalars() {
        let units = vec![
            CodeUnit::Scalar('A'),
            CodeUnit::Surrogate(0xD800),
            CodeUnit::Scalar('\u{1F600}'),
            CodeUnit::Surrogate(0xDC00),
        ];
        let encoded = encode(&units);
        assert_eq!(decode(&encoded), units);
    }

    #[test]
    fn utf16_conversion_combines_valid_pairs_only() {
        let units = from_utf16(&[0x0041, 0xD83D, 0xDE00, 0xD800, 0x0042]);
        assert_eq!(
            units,
            [
                CodeUnit::Scalar('A'),
                CodeUnit::Scalar('\u{1F600}'),
                CodeUnit::Surrogate(0xD800),
                CodeUnit::Scalar('B'),
            ]
        );
    }
}
