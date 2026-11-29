use tsp::{check, CheckPhase};

#[test]
fn rejects_overloads_that_differ_only_by_non_generic_return_type() {
    let result = check(
        r#"
function convert(): Number {
  return 1
}

function convert(): String {
  return ""
}
"#,
    );
    assert!(
        result.diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic
                    .diagnostic
                    .message
                    .contains("duplicate function overload `convert`")
        }),
        "expected return-only overloads to be rejected, got {:?}",
        result.diagnostics
    );
}

#[test]
fn chooses_the_most_specific_overload_by_argument_type() {
    let result = check(
        r#"
class Base {}
class Derived extends Base {}

function pick(value: Base): Number { return 1 }
function pick(value: Derived): Number { return 2 }

const value = pick(new Derived())
"#,
    );
    assert!(
        result.diagnostics.is_empty(),
        "expected the Derived overload to win, got {:?}",
        result.diagnostics
    );
    assert!(result.diagnostics.iter().all(|diagnostic| {
        diagnostic.phase != CheckPhase::Resolve
            || diagnostic.code() != "semantic-error"
            || !diagnostic.diagnostic.message.contains("ambiguous-overload")
    }));
}
