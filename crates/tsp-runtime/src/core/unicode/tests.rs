use super::*;

#[test]
fn full_unicode_uppercase_and_lowercase_mappings_are_applied() {
    assert_eq!(to_uppercase("ß".as_bytes()), b"SS");
    assert_eq!(to_uppercase("straße".as_bytes()), b"STRASSE");
    assert_eq!(to_uppercase("é".as_bytes()), "É".as_bytes());
    assert_eq!(to_uppercase("ﬃ".as_bytes()), b"FFI");
    assert_eq!(to_lowercase("Σ".as_bytes()), "σ".as_bytes());
    assert_eq!(to_lowercase("ΑΣ".as_bytes()), "ας".as_bytes());
    assert_eq!(to_lowercase("ΑΣ.A".as_bytes()), "ασ.a".as_bytes());
    assert_eq!(to_lowercase("ΑΣ Α".as_bytes()), "ας α".as_bytes());
    assert_eq!(to_lowercase("İ".as_bytes()), "i\u{0307}".as_bytes());
}

#[test]
fn case_conversion_preserves_lone_surrogates() {
    let source = [b'a', 0xED, 0xA0, 0x80, b'b'];
    let upper = to_uppercase(&source);
    assert_eq!(upper, [b'A', 0xED, 0xA0, 0x80, b'B']);
}

#[test]
fn trim_uses_ecmascript_whitespace_not_rust_whitespace() {
    let value = "\u{FEFF}\u{00A0}\u{2003} hello \u{3000}\t\u{000B}\u{000C}\u{2028}";
    assert_eq!(trim(value.as_bytes()), b"hello");
    assert_eq!(
        trim_start("\u{00A0}hello\u{00A0}".as_bytes()),
        "hello\u{00A0}".as_bytes()
    );
    assert_eq!(
        trim_end("\u{FEFF}hello\u{2009}".as_bytes()),
        "\u{FEFF}hello".as_bytes()
    );
    assert_eq!(
        trim("\u{0085}a\u{0085}".as_bytes()),
        "\u{0085}a\u{0085}".as_bytes()
    );
    assert_eq!(
        trim("\u{180E}a\u{180E}".as_bytes()),
        "\u{180E}a\u{180E}".as_bytes()
    );
}

#[test]
fn well_formed_replaces_only_unpaired_surrogates() {
    let lone = [b'a', 0xED, 0xA0, 0x80, b'b'];
    assert_eq!(to_well_formed(&lone), [b'a', 0xEF, 0xBF, 0xBD, b'b']);
    let emoji = "\u{1F600}".as_bytes();
    assert_eq!(to_well_formed(emoji), emoji);
    let split_pair = [0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80];
    assert_eq!(to_well_formed(&split_pair), "\u{1F600}".as_bytes());
    let lone_low = [0xED, 0xB8, 0x80];
    assert_eq!(to_well_formed(&lone_low), [0xEF, 0xBF, 0xBD]);
}
