use tsp::check;

#[test]
fn bigint_types_and_literals_are_rejected() {
    for source in [
        "let value: BigInt = 1",
        "const value = 1n",
        "const value = 0xFFn",
        "const value = 1_000n",
    ] {
        let diagnostics = check(source).diagnostics;
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.diagnostic.message.contains("BigInt")
                    || diagnostic
                        .diagnostic
                        .message
                        .contains("cannot find type name")
            }),
            "expected BigInt syntax or type rejection for {source:?}, got {diagnostics:#?}"
        );
    }
}

#[test]
fn int_uses_signed_64_bit_integer_semantics() {
    let result = check(
        r#"
const minimum: Int = Int.getMinValue()
const maximum: Int = Int.getMaxValue()
const minimumLiteral: Int = -9223372036854775807 - 1
const maximumLiteral: Int = 9223372036854775807
"#,
    );
    assert!(
        result.diagnostics.is_empty(),
        "expected signed 64-bit Int declarations to resolve, got {:#?}",
        result.diagnostics
    );
}
