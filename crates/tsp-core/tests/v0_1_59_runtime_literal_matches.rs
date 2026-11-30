use tsp::{check, CheckPhase};

#[test]
fn accepts_exhaustive_runtime_matches_over_literal_types() {
    let result = check(
        r#"
import type { Union } from "std"

function booleanLiteral(value: true): Number {
  return match (value) { true => 1 }
}

function numberLiteral(value: 0): Number {
  return match (value) { -0 => 0 }
}

function radixLiteral(value: 16): Number {
  return match (value) { 0x10 => 1 }
}

function stringLiteral(value: "ready"): Number {
  return match (value) { "ready" => 1 }
}

function mixed(value: Union<true, Union<0, "ready">>): Number {
  return match (value) { (true || -0 || "ready") => 1 }
}

type Numeric = Number

function typed(value: Union<Boolean, Union<0, "ready">>): Number {
  return match (value) {
    true => 1,
    false => 2,
    (number: Numeric) => number,
    "ready" => 3,
  }
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn reports_only_missing_values_in_finite_runtime_matches() {
    let result = check(
        r#"
import type { Union } from "std"

enum Tagged { Item() }

function guarded(value: Union<true, Union<0, "ready">>, enabled: Boolean): Number {
  return match (value) {
    (true || -0) => 1,
    "ready" if (enabled) => 2,
  }
}

function disjoint(value: 0): Number {
  return match (value) { "0" => 1 }
}

function arrayPattern(value: "ready"): Number {
  return match (value) { [_] => 1 }
}

function taggedPattern(value: true): Number {
  return match (value) { Tagged.Item() => 1 }
}
"#,
    );
    let diagnostics = result
        .diagnostics
        .iter()
        .map(|item| {
            (
                item.phase,
                item.diagnostic.code.as_deref(),
                item.diagnostic.message.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        diagnostics,
        [
            (
                CheckPhase::Resolve,
                Some("non-exhaustive-match"),
                "match is not exhaustive; missing `\"ready\"`",
            ),
            (
                CheckPhase::Resolve,
                Some("non-exhaustive-match"),
                "match is not exhaustive; missing `0.0`",
            ),
            (
                CheckPhase::Resolve,
                Some("non-exhaustive-match"),
                "match is not exhaustive; missing `\"ready\"`",
            ),
            (
                CheckPhase::Resolve,
                Some("non-exhaustive-match"),
                "match is not exhaustive; missing `true`",
            ),
        ]
    );
}
