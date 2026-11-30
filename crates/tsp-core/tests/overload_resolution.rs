use tsp::{check, CheckPhase};

fn assert_ok(source: &str) {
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

#[test]
fn prefers_fixed_non_generic_parameters_over_optional_and_rest_overloads() {
    assert_ok(
        r#"
function pick<T>(value: T = 1): Number { return 1 }
function pick(...values: Number[]): Number { return 2 }
function pick(): Number { return 3 }

const selected = pick()
"#,
    );
}

#[test]
fn overloads_select_by_the_inferred_default_parameter_type() {
    let source = r#"
function pick(x = 1): Number { return x }
function pick(x = "s"): String { return x }
function visit(x = 1): void {}
function visit(x = "s"): void {}
visit(42)
visit("text")

class Picker {
  constructor(x = 1) {}
  constructor(x = "s") {}
  pick(x = 1): Number { return x }
  pick(x = "s"): String { return x }
}
const number: Number = pick(42)
const text: String = pick("text")
const instance = new Picker(42)
const methodNumber: Number = instance.pick(42)
const methodText: String = new Picker("text").pick("text")
"#;
    assert_ok(source);
    let rejected = check(&format!("{source}\nvisit(true)")).diagnostics;
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    assert_eq!(rejected[0].code(), "argument-type");
    for (call, wrong_type) in [
        ("pick(42)", "String"),
        ("instance.pick(42)", "String"),
        (r#"pick("text")"#, "Number"),
        (r#"instance.pick("text")"#, "Number"),
    ] {
        let result = check(&format!("{source}\nconst wrong: {wrong_type} = {call}"));
        assert_eq!(
            result.diagnostics.len(),
            1,
            "{call}: {:?}",
            result.diagnostics
        );
        assert_eq!(
            result.diagnostics[0].code(),
            "initializer-type-mismatch",
            "{call}"
        );
    }
}

#[test]
fn overloads_reject_equivalent_inferred_and_annotated_parameter_types() {
    for (source, message) in [
        (
            "function f(x = 1) {}\nfunction f(x: Number = 2) {}",
            "duplicate function overload `f`",
        ),
        (
            "function f(x: Number = 2) {}\nfunction f(x = 1) {}",
            "duplicate function overload `f`",
        ),
        (
            "function f(x = 1) {}\nfunction f(x = 2) {}",
            "duplicate function overload `f`",
        ),
        (
            "class C { f(x = 1) {}\nf(x: Number = 2) {} }",
            "duplicate method overload `C.f`",
        ),
        (
            "class C { constructor(x = 1) {}\nconstructor(x: Number = 2) {} }",
            "duplicate constructor",
        ),
    ] {
        let result = check(source);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "{source}: {:?}",
            result.diagnostics
        );
        assert!(
            result.diagnostics[0].diagnostic.message.contains(message),
            "{source}: {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn aliases_and_their_targets_have_the_same_overload_signature() {
    for (decl, message) in [
        (
            "function f(x: N): Number { return x }\nfunction f(x: Number): String { return \"s\" }",
            "duplicate function overload `f`",
        ),
        (
            "function f(x: N = 2) {}\nfunction f(x = 1) {}",
            "duplicate function overload `f`",
        ),
        (
            "interface I { f(x: N): Number\nf(x: Number): String }",
            "duplicate interface overload `f`",
        ),
        (
            "interface I { (x: N): Number\n(x: Number): String }",
            "duplicate interface call signature",
        ),
        (
            "interface I { new (x: N): I\nnew (x: Number): I }",
            "duplicate interface construct signature",
        ),
    ] {
        let source = format!("{decl}\ntype N = Number");
        let diagnostics = check(&source).diagnostics;
        assert_eq!(diagnostics.len(), 1, "{source}: {diagnostics:?}");
        assert_eq!(diagnostics[0].code(), "duplicate-overload");
        assert!(
            diagnostics[0].diagnostic.message.contains(message),
            "{source}: {diagnostics:?}"
        );
    }

    assert_ok(
        r#"type N = Number
interface I { f(x: N): Number
              f(x: String): String }
interface Shadow<N> { f(x: N): Number
                      f(x: Number): Number }
function f(x: N): Number { return x }
function f(x: String): String { return x }
const n: Number = f(42)
const text: String = f("ok")"#,
    );
}
