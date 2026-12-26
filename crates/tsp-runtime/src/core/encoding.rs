//! Base64 and strict UTF-8 text encoding operations.

use std::fmt;

use super::wtf8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base64Alphabet {
    Standard,
    UrlSafe,
}

impl Base64Alphabet {
    fn table(self) -> &'static [u8; 64] {
        match self {
            Self::Standard => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
            Self::UrlSafe => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
        }
    }

    fn value(self, byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'-' if self == Self::UrlSafe => Some(62),
            b'_' if self == Self::UrlSafe => Some(63),
            b'+' if self == Self::Standard => Some(62),
            b'/' if self == Self::Standard => Some(63),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodingError {
    InvalidBase64,
    InvalidUtf8,
}

impl fmt::Display for EncodingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidBase64 => "invalid base64 text",
            Self::InvalidUtf8 => "invalid UTF-8",
        })
    }
}

impl std::error::Error for EncodingError {}

pub fn base64_encode(bytes: &[u8], alphabet: Base64Alphabet) -> Vec<u8> {
    let table = alphabet.table();
    let mut output = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(table[usize::from(first >> 2)]);
        output.push(table[usize::from(((first & 3) << 4) | (second >> 4))]);
        if chunk.len() > 1 {
            output.push(table[usize::from(((second & 15) << 2) | (third >> 6))]);
        } else {
            output.push(b'=');
        }
        if chunk.len() > 2 {
            output.push(table[usize::from(third & 63)]);
        } else {
            output.push(b'=');
        }
    }
    output
}

pub fn base64_decode(text: &[u8], alphabet: Base64Alphabet) -> Result<Vec<u8>, EncodingError> {
    if text.len() % 4 != 0 {
        return Err(EncodingError::InvalidBase64);
    }
    let mut output = Vec::with_capacity((text.len() / 4) * 3);
    for (chunk_index, chunk) in text.as_chunks::<4>().0.iter().enumerate() {
        let last = chunk_index + 1 == text.len() / 4;
        let mut padding = 0usize;
        let mut values = [0u32; 4];
        for (position, &byte) in chunk.iter().enumerate() {
            if byte == b'=' {
                if !last || position < 2 || (position == 2 && chunk[3] != b'=') {
                    return Err(EncodingError::InvalidBase64);
                }
                padding += 1;
            } else {
                if padding > 0 {
                    return Err(EncodingError::InvalidBase64);
                }
                values[position] = alphabet.value(byte).ok_or(EncodingError::InvalidBase64)?;
            }
        }
        let combined = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
        output.push((combined >> 16) as u8);
        if padding < 2 {
            output.push((combined >> 8) as u8);
        }
        if padding < 1 {
            output.push(combined as u8);
        }
    }
    Ok(output)
}

/// Decodes strict UTF-8 after stripping at most one leading BOM, matching
/// `new TextDecoder("utf-8", { fatal: true }).decode(...)`.
pub fn utf8_decode(bytes: &[u8]) -> Result<Vec<u8>, EncodingError> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    std::str::from_utf8(bytes).map_err(|_| EncodingError::InvalidUtf8)?;
    Ok(bytes.to_vec())
}

/// Encodes canonical WTF-8 text as UTF-8, replacing lone surrogates with U+FFFD.
pub fn utf8_encode(wtf8_bytes: &[u8]) -> Vec<u8> {
    wtf8::encode_utf8_replacing_surrogates(wtf8_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_both_alphabets() {
        let bytes = [0u8, 1, 2, 0xFB, 0xFC, 0xFF];
        assert_eq!(base64_encode(&bytes, Base64Alphabet::Standard), b"AAEC+/z/");
        assert_eq!(base64_encode(&bytes, Base64Alphabet::UrlSafe), b"AAEC-_z_");
        assert_eq!(
            base64_decode(b"AAEC+/z/", Base64Alphabet::Standard),
            Ok(bytes.to_vec())
        );
        assert_eq!(
            base64_decode(b"AAEC-_z_", Base64Alphabet::UrlSafe),
            Ok(bytes.to_vec())
        );
        assert!(base64_encode(&[], Base64Alphabet::Standard).is_empty());
        assert_eq!(base64_decode(b"", Base64Alphabet::Standard), Ok(Vec::new()));
    }

    #[test]
    fn base64_rejects_bad_length_alphabet_and_padding() {
        for invalid in [&b"aGk"[..], b"aGk*", b"a=lk", b"a===", b"aGk=a"] {
            assert_eq!(
                base64_decode(invalid, Base64Alphabet::Standard),
                Err(EncodingError::InvalidBase64)
            );
        }
        assert_eq!(
            base64_decode(b"aGk+", Base64Alphabet::UrlSafe),
            Err(EncodingError::InvalidBase64)
        );
        assert_eq!(
            base64_decode(b"aGk-", Base64Alphabet::Standard),
            Err(EncodingError::InvalidBase64)
        );
    }

    #[test]
    fn strict_utf8_decode_strips_exactly_one_bom() {
        assert_eq!(utf8_decode(b"hi"), Ok(b"hi".to_vec()));
        assert_eq!(utf8_decode(&[0xEF, 0xBB, 0xBF, b'a']), Ok(b"a".to_vec()));
        assert_eq!(
            utf8_decode(&[0xEF, 0xBB, 0xBF, 0xEF, 0xBB, 0xBF, b'a']),
            Ok([0xEF, 0xBB, 0xBF, b'a'].to_vec())
        );
        assert_eq!(utf8_decode(&[0xC0, 0xAF]), Err(EncodingError::InvalidUtf8));
        assert_eq!(
            utf8_decode(&[0xED, 0xA0, 0x80]),
            Err(EncodingError::InvalidUtf8)
        );
    }

    #[test]
    fn text_encoding_encode_replaces_lone_surrogates() {
        let input = [b'a', 0xED, 0xA0, 0x80, b'b'];
        assert_eq!(utf8_encode(&input), [b'a', 0xEF, 0xBF, 0xBD, b'b']);
    }
}
