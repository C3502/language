use super::*;

#[test]
fn parses_and_formats_nested_documents() {
    let tokens = parse(br#" {"b":[1,true,null],"a":"x\u00e9\ud83d\ude00"} "#).expect("valid");
    let compact = String::from_utf8(stringify(&tokens, 0).expect("format")).expect("utf8");
    assert_eq!(compact, r#"{"b":[1,true,null],"a":"xé😀"}"#);
    let pretty = String::from_utf8(stringify(&tokens, 2).expect("format")).expect("utf8");
    assert!(pretty.contains("\n  \"b\": [\n    1,\n"));
}

#[test]
fn rejects_invalid_documents() {
    assert!(parse(b"{\"a\":").is_err());
    assert!(parse(b"[1,2,]").is_err());
    assert!(parse(b"").is_err());
    assert!(parse(b"01").is_err());
    assert!(parse(b"\"\\q\"").is_err());
}

#[test]
fn preserves_lone_surrogates_and_escapes_control_characters() {
    let tokens = parse(br#"["\ud83d","a\u0001b","\u2028"]"#).expect("valid");
    let text = String::from_utf8(stringify(&tokens, 0).expect("format")).expect("utf8");
    assert_eq!(text, "[\"\\ud83d\",\"a\\u0001b\",\"\u{2028}\"]");
}

#[test]
fn formats_numbers_like_ecmascript() {
    let tokens = parse(b"[1e21,-0,1.0,1e-400]").expect("valid");
    let text = String::from_utf8(stringify(&tokens, 0).expect("format")).expect("utf8");
    assert_eq!(text, "[1e+21,0,1,0]");
    let overflow = parse(b"[1e400]").expect("valid");
    assert!(stringify(&overflow, 0).is_err());
}

#[test]
fn stringify_rejects_non_finite_numbers() {
    assert!(stringify(&[TOKEN_NUMBER, 0, 0, 0, 0, 0, 0, 240, 127], 0).is_err());
}

#[test]
fn respects_nesting_limit() {
    let mut text = String::new();
    text.push_str(&"[".repeat(1024));
    text.push('1');
    text.push_str(&"]".repeat(1024));
    assert!(parse(text.as_bytes()).is_ok());
    let mut deeper = String::new();
    deeper.push_str(&"[".repeat(1025));
    deeper.push('1');
    deeper.push_str(&"]".repeat(1025));
    assert!(parse(deeper.as_bytes()).is_err());
}
