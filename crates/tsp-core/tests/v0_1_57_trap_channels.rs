use tsp::{check, parse_syntax, validate_source};

fn assert_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    let codes: Vec<_> = result
        .diagnostics
        .iter()
        .map(|item| item.code().to_owned())
        .collect();
    assert_eq!(codes, expected, "{source}\n{result:?}");
}

#[test]
fn static_impossible_cast_remains_impossible_cast() {
    assert_codes("const bad = 1 as String", &["impossible-cast"]);
    assert_codes(
        r#"
class Base {}
class Child extends Base {}
function narrow(value: Child): void {
  const safe = value as Base
}
"#,
        &[],
    );
}

#[test]
fn static_tuple_index_out_of_bounds_remains_a_compile_diagnostic() {
    let result = check("const tuple: [Number, String] = [1, \"two\"]\nconst bad = tuple[2]");
    assert!(
        result.diagnostics.iter().any(|item| {
            matches!(
                item.code(),
                "tuple-index-out-of-bounds" | "out-of-range-trap"
            )
        }),
        "{result:?}"
    );
}

#[test]
fn array_string_and_tuple_trap_indices_have_stable_static_channels() {
    let source = "function read(text: String, index: Number): void { const value = text[index] }";
    assert_codes(source, &[]);
    let result = check(
        "function read(values: [Number], index: Number): void { const value = values[index] }",
    );
    assert!(
        result.diagnostics.is_empty(),
        "dynamic tuple reads are legal: {result:?}"
    );
}

#[test]
fn known_out_of_range_array_and_string_indices_keep_existing_static_diagnostics() {
    let result = check("const text = \"ab\"\nconst value = text[999]");
    assert!(!result.diagnostics.is_empty(), "{result:?}");
}

#[test]
fn proven_uninitialized_binding_access_has_a_stable_trap_diagnostic() {
    let source_file = parse_syntax("function trigger(): void { const value = value }")
        .expect("source should parse");
    let diagnostics = validate_source(&source_file);
    let codes: Vec<_> = diagnostics
        .iter()
        .filter_map(|diagnostic| diagnostic.code.as_deref())
        .collect();
    assert_eq!(codes, ["uninitialized-binding-trap"], "{diagnostics:?}");
    assert_codes("const value = 1\nconst copy = value", &[]);
}
