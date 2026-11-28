use tsp::{check, CheckPhase};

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

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_function_and_constructor_argument_counts() {
    resolve_ok(
        r#"
function optional(value: Number, label?: String): void {}
optional(1)
optional(1, "one")

function defaulted(value: Number = 0): void {}
defaulted()
defaulted(1)

function rest(first: Number, ...values: Number[]): void {}
rest(1)
rest(1, 2, 3)

function overloaded(value: Number): void {}
function overloaded(value: String): void {}
overloaded(1)
overloaded("one")

class Box {
  constructor(value: Number) {}
}

new Box(1)
Box(1)

class Multi {
  constructor() {}
  constructor(value: Number) {}
}

new Multi()
new Multi(1)
"#,
    );

    assert_code(
        r#"
function single(value: Number): void {}
single()
"#,
        "argument-count",
    );
    assert_code(
        r#"
function single(value: Number): void {}
single(1, 2)
"#,
        "argument-count",
    );
    assert_code(
        r#"
function overloaded(value: Number): void {}
function overloaded(value: String): void {}
overloaded(true)
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Box {
  constructor(value: Number) {}
}

new Box()
"#,
        "argument-count",
    );
    assert_code(
        r#"
class Box {
  constructor(value: Number) {}
}

Box()
"#,
        "argument-count",
    );
}

#[test]
fn skips_argument_counts_when_spreads_can_change_arity() {
    resolve_ok(
        r#"
function none(): void {}
const argumentsList: Number[] = []
none(...argumentsList)
"#,
    );
}
