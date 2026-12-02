use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| diagnostic.diagnostic.to_string())
        .collect()
}

fn resolve_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics.join("; ")
    );
}

fn assert_message(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|message| message.contains(expected)),
        "expected diagnostic containing `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_builtin_operator_results_and_rejects_mismatched_operands() {
    resolve_ok(
        r#"
const number: Number = 1 + 2 * 3
const text: String = "a" + "b"
const bigint: BigInt = 1n + 2n
const compared: Boolean = 1 < 2
const equal: Boolean = 1 == 1
const negated: Number = -1
const inverted: Boolean = !false
"#,
    );

    assert_message(
        r#"const value = "one" - "two""#,
        "operator requires the receiver to implement",
    );
    assert_message(
        r#"const value = 1 && 2"#,
        "logical operators require both operands",
    );
}

#[test]
fn resolves_custom_arithmetic_and_unary_protocols() {
    resolve_ok(
        r#"
import type { Addition, Negation, Comparable } from "std/operator"
import { Ordering } from "std/operator"

class Vector implements Addition<Vector, Vector>, Negation<Vector>, Comparable<Vector> {
  constructor(public x: Number) {}

  add(other: Vector): Vector {
    return new Vector(this.x + other.x)
  }

  negate(): Vector {
    return new Vector(-this.x)
  }

  compareTo(other: Vector): Ordering {
    if (this.x < other.x) {
      return Ordering.Less
    }
    return Ordering.Greater
  }
}

const a: Vector = new Vector(1)
const b: Vector = new Vector(2)
const sum: Vector = a + b
const opposite: Vector = -(new Vector(1))
const ordered: Boolean = a < b
"#,
    );
}

#[test]
fn rejects_objects_without_the_required_operator_protocol() {
    assert_message(
        r#"
class Plain {
  constructor(public value: Number) {}
}

const value = new Plain(1) + new Plain(2)
"#,
        "Addition.add",
    );

    assert_message(
        r#"
import type { Equatable } from "std/operator"

class Left implements Equatable<Left> {
  equals(other: Left): Boolean {
    return true
  }
}

class Right {}

const same = new Left() == new Right()
"#,
        "Equatable.equals",
    );
}
