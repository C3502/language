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
fn checks_standard_index_read_and_write_protocols() {
    resolve_ok(
        r#"
import type {
  IndexReadable as ReadIndex,
  IndexWritable as WriteIndex,
} from "std/operator"
import * as Std from "std/operator"

class Box implements ReadIndex<Number, String>, Std.IndexWritable<Number, String> {
  get(index: Number): String {
    return "value"
  }

  set(index: Number, value: String): void {}
}

const box = new Box()
const value: String = box[0]
box[0] = "next"
box[0] += "!"

class NumberBox implements ReadIndex<Number, Number>, Std.IndexWritable<Number, Number> {
  get(index: Number): Number {
    return 0
  }

  set(index: Number, value: Number): void {}
}

const numbers = new NumberBox()
numbers[0] += 1
numbers[0]++
"#,
    );

    assert_code(
        r#"
import type { IndexReadable, IndexWritable } from "std/operator"

class Box implements IndexReadable<Number, String>, IndexWritable<Number, String> {
  get(index: Number): String {
    return "value"
  }

  set(index: Number, value: String): void {}
}

const box = new Box()
const wrongRead: Number = box[0]
box[0] = 1
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import type { IndexReadable, IndexWritable } from "std/operator"

class Box implements IndexReadable<Number, String>, IndexWritable<Number, String> {
  get(index: Number): String {
    return "value"
  }

  set(index: Number, value: String): void {}
}

const box = new Box()
box[0] = 1
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn rejects_writes_to_read_only_and_non_protocol_containers() {
    assert_code(
        r#"
import type { IndexReadable } from "std/operator"

class ReadOnly implements IndexReadable<Number, String> {
  get(index: Number): String {
    return "value"
  }
}

const box = new ReadOnly()
box[0] = "next"
"#,
        "operator-protocol",
    );

    assert_code(
        r#"
interface IndexReadable<Index, Output> {
  get(index: Index): Output
}

class LocalOnly implements IndexReadable<Number, String> {
  get(index: Number): String {
    return "value"
  }
}

const box = new LocalOnly()
const value = box[0]
"#,
        "operator-protocol",
    );
}

#[test]
fn derives_compound_assignments_from_standard_operator_protocols() {
    resolve_ok(
        r#"
import type { Addition, Subtraction } from "std/operator"

class Counter implements Addition<Counter, Counter>, Subtraction<Counter, Counter> {
  add(other: Counter): Counter {
    return this
  }

  subtract(other: Counter): Counter {
    return this
  }
}

let counter = new Counter()
counter += new Counter()
counter -= new Counter()
"#,
    );

    assert_code(
        r#"
class Plain {
  value: Number = 0
}

let value = new Plain()
value += new Plain()
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
let value: Number = 1
value *= "none"
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
import type { Addition } from "std/operator"

class BadWrite implements Addition<BadWrite, String> {
  add(other: BadWrite): String {
    return ""
  }
}

let value = new BadWrite()
value += value
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn derives_increment_and_decrement_from_literal_one() {
    resolve_ok(
        r#"
import type { Addition, Subtraction } from "std/operator"

class Counter implements Addition<Number, Counter>, Subtraction<Number, Counter> {
  add(step: Number): Counter {
    return this
  }

  subtract(step: Number): Counter {
    return this
  }
}

let counter = new Counter()
counter++
++counter
counter--
--counter
const previous: Counter = counter++
const next: Counter = ++counter

let number: Number = 1
const oldNumber: Number = number++
const newNumber: Number = ++number
"#,
    );

    assert_code(
        r#"
class Plain {
  value: Number = 0
}

let value = new Plain()
value++
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
import type { Addition } from "std/operator"

class Counter implements Addition<Counter, Counter> {
  add(other: Counter): Counter {
    return this
  }
}

let value = new Counter()
value++
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
import type { Addition } from "std/operator"

class BadWrite implements Addition<Number, String> {
  add(step: Number): String {
    return ""
  }
}

let value = new BadWrite()
value++
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn recognizes_operator_protocols_only_by_standard_identity() {
    resolve_ok(
        r#"
import type { Addition as StdAdd } from "std/operator"
import * as Std from "std/operator"

class Aliased implements StdAdd<Aliased, Aliased> {
  add(other: Aliased): Aliased {
    return this
  }
}

class Qualified implements Std.Addition<Qualified, Qualified> {
  add(other: Qualified): Qualified {
    return this
  }
}

const aliased: Aliased = new Aliased() + new Aliased()
const qualified: Qualified = new Qualified() + new Qualified()
"#,
    );

    assert_code(
        r#"
interface Addition<Operand, Output> {
  add(operand: Operand): Output
}

class LocalOnly implements Addition<LocalOnly, LocalOnly> {
  add(other: LocalOnly): LocalOnly {
    return this
  }
}

const value = new LocalOnly() + new LocalOnly()
"#,
        "operator-protocol",
    );
}
