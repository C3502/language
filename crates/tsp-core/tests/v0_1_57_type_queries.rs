use tsp::check;

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn extracts_static_types_from_values_and_type_aliases() {
    resolve_ok(
        r#"
const source: Number = 1
type SourceType = typeof source

const copy: SourceType = 2

function read(value: String): Number {
  return 0
}

type Reader = typeof read
const reader: Reader = read
"#,
    );
}

#[test]
fn extracts_constructor_types_and_supports_construction_through_values() {
    resolve_ok(
        r#"
class Model {
  constructor(public name: String) {}
}

const factory: typeof Model = Model
const model: Model = new factory("value")
const called: Model = factory("value")
"#,
    );
}
