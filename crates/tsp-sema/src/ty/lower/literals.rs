//! Literal type lowering and numeric/string literal parsing.

use tsp_syntax::ast::LiteralType;

use super::TypeLowerer;
use crate::ty::arena::{LiteralTypeValue, Type, TypeId};

impl<'a> TypeLowerer<'a> {
    pub(super) fn lower_literal(&mut self, literal: &LiteralType) -> TypeId {
        match literal {
            LiteralType::Int {
                negative,
                raw,
                span,
            } => match parse_int(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::Int(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::Float {
                negative,
                raw,
                span,
            } => match parse_float(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::float(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::String { raw, .. } => {
                self.world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::String(unescape_string(
                        raw,
                    ))))
            }
            LiteralType::Boolean { value, .. } => self
                .world
                .arena
                .intern(Type::Literal(LiteralTypeValue::Bool(*value))),
            LiteralType::Null(_) => TypeId::NULL,
            LiteralType::Undefined(_) => TypeId::UNDEFINED,
        }
    }
}
pub(crate) fn parse_int(negative: bool, raw: &str) -> Option<i64> {
    let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    let (negative, digits) = cleaned
        .strip_prefix('-')
        .map_or((negative, cleaned.as_str()), |rest| (true, rest));
    let digits = digits.to_ascii_lowercase();
    let (radix, digits) = if let Some(r) = digits.strip_prefix("0x") {
        (16, r)
    } else if let Some(r) = digits.strip_prefix("0b") {
        (2, r)
    } else if let Some(r) = digits.strip_prefix("0o") {
        (8, r)
    } else {
        (10, digits.as_str())
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == i64::MAX as u128 + 1 {
            Some(i64::MIN)
        } else {
            (magnitude <= i64::MAX as u128).then(|| -(magnitude as i64))
        }
    } else {
        (magnitude <= i64::MAX as u128).then_some(magnitude as i64)
    }
}
pub(crate) fn parse_float(negative: bool, raw: &str) -> Option<f64> {
    let mut cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    if negative && !cleaned.starts_with('-') {
        cleaned.insert(0, '-');
    }
    cleaned.parse().ok()
}
pub(crate) fn unescape_string(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
        .unwrap_or(raw);
    let (mut out, mut chars) = (String::new(), inner.chars().peekable());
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
                    match (digits.len() == 4).then(|| decode_hex(&digits)).flatten() {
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
    use super::unescape_string;

    #[test]
    fn decodes_valid_escapes() {
        assert_eq!(
            unescape_string(r#""a\n\t\0\b\f\v\'\"\\""#),
            "a\n\t\0\u{8}\u{c}\u{b}'\"\\"
        );
        assert_eq!(unescape_string(r#""\x41\u0042\u{1F600}""#), "AB\u{1F600}");
    }

    #[test]
    fn preserves_invalid_escapes_verbatim() {
        assert_eq!(unescape_string(r#""\q""#), r#"\q"#);
        assert_eq!(unescape_string(r#""\xZZ""#), r#"\xZZ"#);
        assert_eq!(unescape_string(r#""\x4""#), r#"\x4"#);
        assert_eq!(unescape_string(r#""\u12""#), r#"\u12"#);
        assert_eq!(unescape_string(r#""\u{110000}""#), r#"\u{110000}"#);
        assert_eq!(unescape_string(r#""\u{D800}""#), r#"\u{D800}"#);
        assert_eq!(unescape_string("\"a\\\nb\""), "a\\\nb");
        assert_eq!(unescape_string("trailing\\"), "trailing\\");
    }
}
