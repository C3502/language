use tsp::{check, CheckPhase};

fn assert_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    let codes = result
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.phase, diagnostic.code()))
        .collect::<Vec<_>>();
    let expected = expected
        .iter()
        .map(|code| (CheckPhase::Resolve, *code))
        .collect::<Vec<_>>();
    assert_eq!(codes, expected, "{source}\n{:#?}", result.diagnostics);
}

#[test]
fn forwards_optional_values_to_optional_and_default_parameters() {
    assert_codes(
        r#"
import { type Optional, Transparent } from "std"
@Transparent
enum Maybe<T> { T, undefined }
function read(value?: Number): String { return "ok" }
class Reader {
  constructor(value: Number = 0) {}
  read(value: Number = 0): String { return "ok" }
}
function forward(value: Optional<Number>, other: Maybe<Number>, args: [Optional<Number>]): void {
  const reader = new Reader(value)
  reader.read(other)
  read(value)
  read(other)
  read(...args)
  new Reader(...args)
  const method = reader.read
  method(value)
  method(...args)
}
"#,
        &[],
    );
}

#[test]
fn function_references_keep_the_return_type_for_undefined_and_optional_values() {
    assert_codes(
        r#"
import type { Optional } from "std"
function read(value: Number = 0): String { return "ok" }
const ref = read
function forward(value: Optional<Number>): void {
  const a: Number = ref(undefined)
  const b: Number = ref(value)
  const c: Number = ref(...[undefined])
}
"#,
        &["initializer-type-mismatch"; 3],
    );
}

#[test]
fn overloads_require_one_signature_to_accept_the_whole_argument() {
    assert_codes(
        r#"
import type { Optional, Union } from "std"
function read(value?: Number): Number { return 1 }
function read(value: String): String { return value }
const ref = read
function forward(n: Optional<Number>, mixed: Union<Number, String>): void {
  const a: String = read(n)
  const b: String = ref(n)
  read(mixed)
  ref(mixed)
}
"#,
        &[
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "argument-type",
            "argument-type",
        ],
    );
}

#[test]
fn generic_calls_infer_from_present_values_and_skip_defaulted_positions() {
    assert_codes(
        r#"
import type { Optional } from "std"
function choose<T>(first: T, second?: T): T { return first }
declare function pick<T extends Number = Number>(value?: T): T
class Box<T> { constructor(public first: T, second?: T) {} }
function forward(value: Optional<Number>): void {
  const a: Number = choose(1, undefined)
  const b: Number = choose(1, value)
  const c: Number = pick(value)
  const d: Number = pick(undefined)
  const e: Number = pick<Number>(undefined)
  const box: Box<Number> = new Box(1, value)
}
"#,
        &[],
    );
}

#[test]
fn exact_spread_infers_later_parameters_after_an_undefined_default() {
    assert_codes(
        r#"
function read<T>(first: String = "", second: T): T { return second }
function forward(args: [undefined, Number]): void {
  const inferred = read(...args)
  const mismatch: String = inferred
}
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn rejects_undefined_for_required_numbers_and_checks_every_present_member() {
    const PREFIX: &str = r#"
import type { Optional, Nullish } from "std"
function required(value: Number): void {}
function optional(value?: Number): void {}
class Reader { constructor(value: Number = 0) {} }
const ref = optional
"#;
    for call in [
        "required(undefined)",
        "required(n)",
        "optional(s)",
        "optional(null)",
        "optional(both)",
        "ref(both)",
        "new Reader(s)",
    ] {
        let source = format!("{PREFIX}\nfunction forward(n: Optional<Number>, s: Optional<String>, both: Nullish<Number>): void {{ {call} }}");
        let result = check(&source);
        assert!(
            !result.diagnostics.is_empty()
                && result
                    .diagnostics
                    .iter()
                    .all(|d| d.phase == CheckPhase::Resolve && d.code() == "argument-type"),
            "{source}\n{:#?}",
            result.diagnostics
        );
    }
}

#[test]
fn overloads_distinguish_explicit_undefined_and_report_equal_matches() {
    assert_codes(
        r#"
function pick(value: Number = 1): Number { return value }
function pick(value: undefined): String { return "" }
function ambiguous(value?: Number): Number { return 1 }
function ambiguous(value?: String): String { return "" }
const picked = pick
const either = ambiguous
const a: Number = pick(undefined)
const b: Number = picked(undefined)
ambiguous(undefined)
either(undefined)
"#,
        &[
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "ambiguous-overload",
            "ambiguous-overload",
        ],
    );
}

#[test]
fn generic_references_use_the_same_evidence_as_the_declaration() {
    assert_codes(
        r#"
import type { Optional } from "std"
declare function pick<T extends Number = Number>(value?: T): T
const ref = pick
function forward(n: Optional<Number>, bad: Optional<String>): void {
  const valid: Number = ref(undefined)
  const a: String = ref(n)
  const b: String = ref(undefined)
  const c: String = ref<Number>(undefined)
  ref(bad)
}
"#,
        &[
            "initializer-type-mismatch",
            "type-argument-constraint",
            "initializer-type-mismatch",
            "type-argument-constraint",
        ],
    );
}

#[test]
fn explicitly_undefined_capable_required_parameters_still_require_a_position() {
    assert_codes(
        r#"
import { Transparent } from "std"
@Transparent
enum Maybe<T> { T, undefined }
function read(value: Maybe<Number>): void {}
const ref = read
read(undefined)
ref(undefined)
read()
ref()
"#,
        &["argument-count"; 2],
    );
}

#[test]
fn constructors_select_a_required_undefined_over_a_default() {
    assert_codes(
        r#"
class Pick {
  constructor(value: Number = 1) {}
  constructor(value: undefined) {}
}
class Ambiguous {
  constructor(value?: Number) {}
  constructor(value?: String) {}
}
new Pick(undefined)
new Ambiguous(...[undefined])
"#,
        &["ambiguous-overload"],
    );
}

#[test]
fn only_optional_positions_ignore_undefined_during_inference() {
    assert_codes(
        r#"
declare function optional<T>(value?: T): T
function required<T>(value: T): T { return value }
const ref = optional
const actual: undefined = required(undefined)
const a: Number = optional(undefined)
const b: Number = ref(undefined)
optional(undefined)
ref(undefined)
"#,
        &["generic-inference"; 2],
    );
}

#[test]
fn a_narrower_optional_overload_precedes_default_tiebreaks() {
    assert_codes(
        r#"
import type { Optional } from "std"
function pick(value: unknown): String { return "" }
function pick(value: Number = 0): Number { return value }
const ref = pick
function forward(n: Optional<Number>): void {
  const a: String = pick(n)
  const b: String = ref(undefined)
}
"#,
        &["initializer-type-mismatch"; 2],
    );
}
