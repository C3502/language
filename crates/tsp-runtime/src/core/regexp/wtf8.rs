//! Lossless WTF-8 to UTF-16 code-unit conversion for the regular-expression
//! ABI. Canonical WTF-8 stores lone surrogates as 3-byte sequences, so this
//! must never go through `str::from_utf8`.

pub(crate) fn to_utf16(bytes: &[u8]) -> Vec<u16> {
    let units = crate::core::wtf8::decode(bytes);
    crate::core::wtf8::to_utf16(&units)
}
