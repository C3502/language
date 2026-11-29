use tsp::check;

fn resolve_ok(source: &str) {
    let result = check(source);
    assert!(
        result.diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn readonly_generic_parameters_are_covariant() {
    resolve_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: T
}

function accept(value: Box<Base>): Number { return 1 }
function run(value: Box<Derived>): Number { return accept(value) }
"#,
    );
}
