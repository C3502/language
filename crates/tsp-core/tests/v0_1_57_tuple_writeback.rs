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
fn checks_mutable_tuple_compound_assignments_and_updates() {
    resolve_ok(
        r#"
let pair: [Number, String] = [1, "one"]
pair[0] += 1
pair[1] += "!"
pair[0]++
"#,
    );

    assert_code(
        r#"
let pair: [Number] = [1]
pair[1] += 1
"#,
        "tuple-index-out-of-bounds",
    );
}

#[test]
fn rejects_compound_assignments_and_updates_on_readonly_tuples() {
    assert_code(
        r#"
const pair: readonly [Number, String] = [1, "one"]
pair[0] += 1
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
const pair: readonly [Number, String] = [1, "one"]
pair[1]++
"#,
        "operator-protocol",
    );
}

#[test]
fn checks_nullish_assignment_writeback_for_readonly_tuples() {
    assert_code(
        r#"
const pair: readonly [Number, String] = [1, "one"]
pair[0] ??= 2
"#,
        "operator-protocol",
    );
}

#[test]
fn checks_nullish_assignment_writeback_for_string_indices() {
    assert_code(
        r#"
let text: String = "one"
text[0] ??= "next"
"#,
        "operator-protocol",
    );
}

#[test]
fn checks_nullish_assignment_writeback_against_indexed_storage() {
    assert_code(
        r#"
import type { IndexReadable, IndexWritable } from "std/operator"

class Box implements IndexReadable<Number, String>, IndexWritable<Number, String> {
  get(index: Number): String {
    return ""
  }

  set(index: Number, value: String): void {}
}

const box = new Box()
box[0] ??= 1
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn requires_compound_assignment_results_to_match_storage_types() {
    assert_code(
        r#"
import type { Addition } from "std/operator"

class TextValue implements Addition<Number, String> {
  add(step: Number): String {
    return ""
  }
}

let pair: [TextValue] = [new TextValue()]
pair[0] += 1
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn dynamic_tuple_writes_are_safe_for_every_possible_destination() {
    resolve_ok(
        r#"
import type { Union } from "std"
function write(t: [Number, String, Number], k: Union<0, 2>): void { t[k] = 2 }
function read(t: [Number, String], k: Number): Union<Number, String> { return t[k] }
function same(t: [Number, Number], k: Number): void { t[k]++ }
"#,
    );
    for write in ["t[i] = 1", "[t[i]] = [1]"] {
        assert_code(
            &format!("function wrong(t: [Number, String], i: Number): void {{ {write} }}"),
            "assignment-type-mismatch",
        );
    }
}
