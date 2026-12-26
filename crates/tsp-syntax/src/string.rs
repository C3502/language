//! Shared cooking rules for quoted strings and template fragments.

/// Decodes a surrogate pair if `next` starts with a fixed-width low-surrogate escape.
pub(crate) fn following_low_surrogate(
    high: u16,
    mut next: impl Iterator<Item = char>,
) -> Option<char> {
    if !(0xD800..=0xDBFF).contains(&high) || next.next()? != '\\' || next.next()? != 'u' {
        return None;
    }
    let low = (0..4).try_fold(0, |low, _| Some((low << 4) | next.next()?.to_digit(16)?))?;
    if !(0xDC00..=0xDFFF).contains(&low) {
        return None;
    }
    char::from_u32(0x10000 + ((u32::from(high) - 0xD800) << 10) + (low - 0xDC00))
}

/// Decodes a quoted string literal, preserving malformed escapes for recovery.
pub fn decode_string_literal(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
        .unwrap_or(raw);
    decode_text(inner, false)
}

/// Decodes a template fragment (without delimiters or interpolations).
pub fn decode_template_text(text: &str) -> String {
    decode_text(text, true)
}

fn decode_text(text: &str, template: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(current) = chars.next() {
        if current != '\\' {
            out.push(current);
            continue;
        }
        let Some(escaped) = chars.next() else {
            out.push('\\');
            break;
        };
        match escaped {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'v' => out.push('\u{000B}'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '`' | '$' if template => out.push(escaped),
            '\r' if template => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '\n' | '\u{2028}' | '\u{2029}' if template => {}
            'x' => {
                let digits = take_hex_digits(&mut chars, 2);
                match (digits.len() == 2).then(|| decode_hex(&digits)).flatten() {
                    Some(character) => out.push(character),
                    None => push_invalid_escape(&mut out, "x", &digits),
                }
            }
            'u' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut digits = String::new();
                    let mut closed = false;
                    while let Some(&c) = chars.peek() {
                        if c == '}' {
                            chars.next();
                            closed = true;
                            break;
                        }
                        if !c.is_ascii_hexdigit() {
                            break;
                        }
                        chars.next();
                        digits.push(c);
                    }
                    match closed.then(|| decode_hex(&digits)).flatten() {
                        Some(character) => out.push(character),
                        None => {
                            out.push_str("\\u{");
                            out.push_str(&digits);
                            if closed {
                                out.push('}');
                            }
                        }
                    }
                } else {
                    let digits = take_hex_digits(&mut chars, 4);
                    let unit = (digits.len() == 4)
                        .then(|| u16::from_str_radix(&digits, 16).ok())
                        .flatten();
                    let scalar = unit.and_then(|unit| {
                        let mut remainder = chars.clone();
                        let pair = following_low_surrogate(unit, remainder.by_ref().take(6));
                        if pair.is_some() {
                            chars = remainder;
                        }
                        pair.or_else(|| char::from_u32(u32::from(unit)))
                    });
                    match scalar {
                        Some(character) => out.push(character),
                        None => push_invalid_escape(&mut out, "u", &digits),
                    }
                }
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// Reads at most `limit` hex digits from `chars`, stopping before the first
/// non-hex character.
fn take_hex_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, limit: usize) -> String {
    let mut digits = String::new();
    while digits.len() < limit {
        match chars.peek() {
            Some(&c) if c.is_ascii_hexdigit() => {
                digits.push(c);
                chars.next();
            }
            _ => break,
        }
    }
    digits
}

/// Decodes hexadecimal escape digits into a Unicode scalar value.
fn decode_hex(digits: &str) -> Option<char> {
    u32::from_str_radix(digits, 16)
        .ok()
        .and_then(char::from_u32)
}

/// Preserves an invalid escape verbatim so the backslash is never dropped.
fn push_invalid_escape(out: &mut String, kind: &str, digits: &str) {
    out.push('\\');
    out.push_str(kind);
    out.push_str(digits);
}

#[cfg(test)]
mod unescape_tests {
    use super::decode_string_literal;

    #[test]
    fn decodes_valid_escapes() {
        assert_eq!(
            decode_string_literal(r#""a\n\t\0\b\f\v\'\"\\""#),
            "a\n\t\0\u{8}\u{c}\u{b}'\"\\"
        );
        assert_eq!(
            decode_string_literal(r#""\x41\u0042\u{1F600}""#),
            "AB\u{1F600}"
        );
        assert_eq!(decode_string_literal(r#""\uD83D\uDE00""#), "😀");
        assert_eq!(super::decode_template_text(r"\uD83D\uDE00"), "😀");
    }

    #[test]
    fn preserves_invalid_escapes_verbatim() {
        assert_eq!(decode_string_literal(r#""\q""#), r#"\q"#);
        assert_eq!(decode_string_literal(r#""\xZZ""#), r#"\xZZ"#);
        assert_eq!(decode_string_literal(r#""\x4""#), r#"\x4"#);
        assert_eq!(decode_string_literal(r#""\u12""#), r#"\u12"#);
        assert_eq!(decode_string_literal(r#""\u{110000}""#), r#"\u{110000}"#);
        assert_eq!(decode_string_literal(r#""\u{D800}""#), r#"\u{D800}"#);
        assert_eq!(decode_string_literal("\"a\\\nb\""), "a\\\nb");
        assert_eq!(decode_string_literal("trailing\\"), "trailing\\");
    }
}
