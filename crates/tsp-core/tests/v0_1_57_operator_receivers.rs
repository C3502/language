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
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn resolves_operator_protocols_inherited_by_interface_receivers() {
    resolve_ok(
        r#"
import type {
  Addition,
  Equatable,
  IndexReadable,
  IndexWritable,
} from "std/operator"

interface Count extends Addition<Number, Number> {}
interface Key extends Equatable<String> {}
interface Slot extends IndexReadable<Number, String>, IndexWritable<Number, String> {}

function add(value: Count, step: Number): Number {
  return value + step
}

function equal(value: Key, key: String): Boolean {
  return value == key
}

function read(value: Slot): String {
  return value[0]
}

function write(value: Slot): void {
  value[0] = "next"
}
"#,
    );
}

#[test]
fn requires_standard_index_writes_to_return_void() {
    assert_code(
        r#"
import type { IndexReadable, IndexWritable } from "std/operator"

class Box implements IndexReadable<Number, String>, IndexWritable<Number, String> {
  get(index: Number): String {
    return ""
  }

  set(index: Number, value: String): Number {
    return 1
  }
}
"#,
        "implements-member-type",
    );
}

#[test]
fn requires_standard_equality_to_return_boolean() {
    assert_code(
        r#"
import type { Equatable } from "std/operator"

class Token implements Equatable<Token> {
  equals(other: Token): Number {
    return 1
  }
}
"#,
        "implements-member-type",
    );
}

#[test]
fn requires_standard_comparison_to_return_ordering() {
    assert_code(
        r#"
import { Ordering } from "std/operator"
import type { Comparable } from "std/operator"

class Token implements Comparable<Token> {
  compareTo(other: Token): Boolean {
    return true
  }
}
"#,
        "implements-member-type",
    );
}

#[test]
fn accepts_matching_standard_operator_implementations() {
    resolve_ok(
        r#"
import { Ordering } from "std/operator"
import type {
  Equatable,
  IndexReadable,
  IndexWritable,
  Comparable,
} from "std/operator"

class Token implements Equatable<Token>, Comparable<Token> {
  equals(other: Token): Boolean {
    return true
  }

  compareTo(other: Token): Ordering {
    return Ordering.Equal
  }
}

class Slot implements IndexReadable<Number, String>, IndexWritable<Number, String> {
  get(index: Number): String {
    return ""
  }

  set(index: Number, value: String): void {}
}

const same: Boolean = new Token() == new Token()
const ordered: Boolean = new Token() < new Token()

const slot = new Slot()
const value: String = slot[0]
slot[0] = "next"
"#,
    );
}
