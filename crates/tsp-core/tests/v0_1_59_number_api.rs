use tsp::check;

fn diagnostic_messages(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

#[test]
fn removed_number_and_weakref_surfaces_are_rejected() {
    for source in [
        "const value = new Int(42)",
        "const value = Int.prototype",
        "const value = WeakRef",
        "const value = new WeakRef(\"kept\")",
    ] {
        let messages = diagnostic_messages(source);
        assert!(
            !messages.is_empty(),
            "expected removed API to be rejected: {source}"
        );
    }
}

#[test]
fn localized_number_methods_are_rejected() {
    for source in [
        "const value = (1).toLocaleString()",
        "const value = \"a\".localeCompare(\"b\")",
        "const value = \"a\".toLocaleLowerCase()",
        "const value = \"A\".toLocaleUpperCase()",
    ] {
        let messages = diagnostic_messages(source);
        assert!(
            !messages.is_empty(),
            "expected removed localized method to be rejected: {source}"
        );
    }
}

#[test]
fn numeric_classes_use_explicit_int_and_float_apis() {
    let result = check(
        r#"
const integer: Int = 42
const floating: Float = 1.25
const parsedInteger = Int.parse("42")
const parsedFloat = Float.parse("1.25")
const minimum: Int = Int.getMinValue()
const maximum: Int = Int.getMaxValue()
"#,
    );
    assert!(
        result.diagnostics.is_empty(),
        "expected Int and Float APIs to resolve, got {:#?}",
        result.diagnostics
    );
}
