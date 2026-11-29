use tsp::{check, CheckPhase};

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
            || diagnostic.diagnostic.code.as_deref() != Some("ambiguous-overload")
    }));
}
