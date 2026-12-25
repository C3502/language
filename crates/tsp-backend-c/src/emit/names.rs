//! C11 identifier sanitization and literal formatting helpers.

const C_KEYWORDS: &[&str] = &[
    "auto",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "bool",
    "true",
    "false",
    "NULL",
];

/// Turns a source or mangled TSP name into a readable, collision-free C
/// identifier fragment.  Callers always add a unique `tsp_*` prefix.
pub fn c_ident(raw: &str) -> String {
    let mut result = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            result.push(ch);
        } else {
            result.push('_');
        }
    }
    if result.is_empty() {
        result.push_str("value");
    }
    if result.starts_with(|ch: char| ch.is_ascii_digit()) {
        result.insert(0, '_');
    }
    if C_KEYWORDS.contains(&result.as_str()) {
        result.push('_');
    }
    result
}

/// Renders a Rust string as a C11 string literal with octal escapes for
/// non-printable and non-ASCII bytes so the generated source stays portable.
pub fn c_string_literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for byte in value.as_bytes() {
        match *byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7E => out.push(*byte as char),
            other => {
                out.push('\\');
                out.push((b'0' + (other >> 6)) as char);
                out.push((b'0' + ((other >> 3) & 0x07)) as char);
                out.push((b'0' + (other & 0x07)) as char);
            }
        }
    }
    out.push('"');
    out
}

/// Renders a 64-bit signed integer as a warning-free C11 literal.
pub fn c_int_literal(value: i64) -> String {
    if value == i64::MIN {
        "INT64_MIN".to_string()
    } else if value < 0 {
        format!("(-INT64_C({}))", value.unsigned_abs())
    } else {
        format!("INT64_C({value})")
    }
}

/// Renders an IEEE-754 double as a C11 literal that preserves exact bits,
/// including NaN, infinities, and negative zero.
pub fn c_float_literal(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "(-INFINITY)".to_string()
        } else {
            "INFINITY".to_string()
        };
    }
    let text = format!("{value:?}");
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}
