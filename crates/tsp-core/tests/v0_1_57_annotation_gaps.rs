use tsp::{check, check_project_sources, project::ProjectSource};

fn messages(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.diagnostic.message.clone())
        .collect()
}

fn assert_ok(source: &str) {
    let found = messages(source);
    assert!(
        found.is_empty(),
        "expected no diagnostics:\n{source}\n{found:#?}"
    );
}

fn assert_error_contains(source: &str, expected: &str) {
    let found = messages(source);
    assert!(
        found.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}:\n{source}\n{found:#?}"
    );
}

fn project_messages(sources: &[ProjectSource]) -> Vec<String> {
    check_project_sources(sources)
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.message)
        .collect()
}

#[test]
fn rejects_unknown_annotation_parameter_named_types() {
    assert_error_contains(
        r#"
interface Mystery {}

annotation Marker {
  constructor(public value: Mystery) {}
}
"#,
        "annotation constructor parameter types",
    );

    assert_error_contains(
        r#"
annotation Marker {
  constructor(public value: UnknownType) {}
}
"#,
        "annotation constructor parameter types",
    );

    assert_error_contains(
        r#"
namespace Types {
  export interface Alias {}
}

annotation Marker {
  constructor(public value: Types.Alias) {}
}
"#,
        "annotation constructor parameter types",
    );
}

#[test]
fn rejects_unknown_annotation_argument_types() {
    let source = r#"
enum Direction { Left = 0, Right }

interface Unknown {}

annotation Marker {
  constructor(public value: Unknown) {}
}

@Marker(Direction.Left)
class Subject {}
"#;
    assert_error_contains(source, "annotation argument type");
}

#[test]
fn rejects_transparent_on_non_interface_declarations() {
    assert_error_contains(
        r#"
import { Transparent } from "std"

@Transparent
class Subject {}
"#,
        "`@Transparent` is only allowed on interface declarations",
    );

    assert_error_contains(
        r#"
import { Transparent } from "std"

@Transparent
function subject(): void {}
"#,
        "`@Transparent` is only allowed on interface declarations",
    );
}

#[test]
fn rejects_transparent_interface_members_and_declaration_merging() {
    assert_error_contains(
        r#"
import { Transparent } from "std"

@Transparent
interface Subject {
  method(): void { return }
}
"#,
        "`@Transparent` interfaces must have an empty body",
    );

    assert_error_contains(
        r#"
import { Transparent } from "std"

@Transparent
interface Subject {}
@Transparent
interface Subject {}
"#,
        "cannot have declaration merges",
    );

    assert_ok(
        r#"
import { Transparent } from "std"

interface Left { readonly left: Number }

@Transparent
interface Subject extends Left {}
"#,
    );
}

#[test]
fn enforces_inherited_annotation_declaration_target() {
    assert_ok(
        r#"
import { Inherited } from "std"

@Inherited
annotation Marker {}
"#,
    );

    assert_error_contains(
        r#"
import { Inherited } from "std"

@Inherited
class Subject {}
"#,
        "`@Inherited` is only allowed on annotation declarations",
    );
}

#[test]
fn validates_retention_policy_arguments() {
    assert_ok(
        r#"
import { Retention, RetentionPolicy } from "std"

@Retention(RetentionPolicy.Binary)
annotation Marker {}
"#,
    );

    assert_error_contains(
        r#"
import { Retention } from "std"

@Retention
annotation Marker {}
"#,
        "`@Retention` requires exactly one retention policy",
    );

    assert_error_contains(
        r#"
import { Retention, RetentionPolicy } from "std"

@Retention(RetentionPolicy.Invalid)
annotation Marker {}
"#,
        "`@Retention` requires RetentionPolicy.Source, RetentionPolicy.Binary, or RetentionPolicy.Runtime",
    );
}

#[test]
fn evaluates_const_bindings_in_their_declaration_scope() {
    assert_ok(
        r#"
annotation Marker {
  constructor(value: 42 = result) {}
}

const base = 40
export const result = base + 2

@Marker(result)
class Outer {}

function example(base: Number): void {
  @Marker(result)
  class Inner {}

  const local = 42
  @Marker(local)
  class Local {}

  {
    const local = 0
    @Marker(local + result)
    class Nested {}
  }
}
"#,
    );

    assert_error_contains(
        r#"
annotation Marker { constructor(value: Number) {} }
const value = 42
function example(value: Number): void {
  @Marker(value)
  class Inner {}
}
"#,
        "runtime variables",
    );
}

#[test]
fn rejects_cycles_and_runtime_initializers_in_const_annotations() {
    assert_error_contains(
        r#"
annotation Marker { constructor(value: Number) {} }
const first = second
const second = first
@Marker(first)
class Subject {}
"#,
        "cyclic",
    );
    assert_error_contains(
        r#"
annotation Marker { constructor(value: Number) {} }
function getValue(): Number { return 42 }
const value = getValue()
@Marker(value)
class Subject {}
"#,
        "deterministic Number",
    );
}

#[test]
fn evaluates_imported_const_bindings_in_annotation_arguments() {
    let sources = vec![
        ProjectSource::new(
            "constants.tsp",
            r#"
const base = 40
export const answer = base + 2
export let runtimeValue = 1
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import * as Constants from "./constants"

annotation Marker {
  constructor(public value: 42) {}
}

@Marker(Constants.answer)
class Good {}

@Marker(Constants.runtimeValue)
class Bad {}
"#,
        ),
    ];
    let found = check_project_sources(&sources);
    let [error] = found.as_slice() else {
        panic!("expected one error on the mutable import: {found:#?}");
    };
    assert_eq!(error.path, sources[1].path);
    assert_eq!(
        error.diagnostic.code.as_deref(),
        Some("annotation-parameter-type")
    );
    let span = error.diagnostic.span;
    assert_eq!(
        &sources[1].source[span.start..span.end],
        "Constants.runtimeValue"
    );
}

#[test]
fn resolves_annotation_conversions_through_std_declaration_identity() {
    assert_ok(
        r#"
import { Number as ToNumber, Boolean as String } from "std"
import * as Std from "std"

annotation Marker {
  constructor(public count: 42, public text: "42", public flag: true, public size: 42n) {}
}

@Marker(Number("42"), Std.String(42), Boolean(1), BigInt("42"))
class Implicit {}

@Marker(ToNumber("42"), (Std["String"])(42), String("false"), Std.BigInt("42"))
class Explicit {}

annotation WithDefault {
  constructor(public count: 42 = ToNumber("42")) {}
}

const answer = ToNumber("42")
function scope(ToNumber: Number): void {
  @Marker(answer, Std.String(42), Boolean(1), BigInt("42"))
  class Subject {}
}
"#,
    );
}

#[test]
fn annotation_conversions_respect_lexical_shadowing() {
    assert_error_contains(
        r#"
function Number(value: Number): Number { return 42 }
const value = Number(0)
annotation Marker { constructor(public value: Number) {} }
@Marker(value)
class Subject {}
"#,
        "deterministic Number",
    );
    assert_error_contains(
        r#"
import { Number as ToNumber } from "std"
annotation Marker { constructor(public value: 42) {} }
function scope(): void {
  const ToNumber = (text: String) => 0
  @Marker(ToNumber("42"))
  class Subject {}
}
"#,
        "deterministic Number",
    );
    assert_error_contains(
        r#"
import * as Std from "std"
annotation Marker { constructor(public value: 42) {} }
function scope(): void {
  const Std = 0
  @Marker(Std.Number("42"))
  class Subject {}
}
"#,
        "ordinary function calls",
    );
    assert_error_contains(
        r#"
import type { Number as ToNumber } from "std"
annotation Marker { constructor(public value: 42) {} }
@Marker(ToNumber("42"))
class Subject {}
"#,
        "deterministic Number",
    );

    let diagnostics = check_project_sources(&[
        ProjectSource::new("lib.tsp", "export function value(): Number { return 42 }"),
        ProjectSource::new(
            "main.tsp",
            r#"
import { value as Number } from "./lib"
const result = Number()
annotation Marker { constructor(public value: 42) {} }
@Marker(result)
class Subject {}
"#,
        ),
    ]);
    assert!(
        diagnostics.iter().any(|diagnostic| diagnostic
            .diagnostic
            .message
            .contains("ordinary function calls")),
        "{diagnostics:#?}"
    );
}

#[test]
fn annotations_follow_reexported_std_conversion_identities() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "bridge.tsp",
            r#"
export { Number as toNumber } from "std"
export * as Std from "std"
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { toNumber, Std } from "./bridge"
import * as Bridge from "./bridge"

annotation Marker {
  constructor(public count: 42, public text: "42") {}
}

@Marker(toNumber("42"), Std.String(42))
class Direct {}

@Marker(Bridge.toNumber("42"), Bridge.Std.String(42))
class Namespaced {}
"#,
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn evaluates_match_guards_bindings_and_block_results() {
    assert_ok(
        r#"
annotation Marker { constructor(value: 42) {} }
enum Direction { Left = 0, Right }
const direction = Direction.Right
const result = match (direction) {
  Direction.Left => 0,
  Direction.Right => 42,
}

@Marker(result)
class First {}

@Marker(match ([0, result, 2]) {
  [0, value, ...rest] if (rest[0] == 1) => 0,
  [0, value, ...rest] if (rest[0] == 2) => {
    yield value
  },
  _ => 0,
})
class Second {}

@Marker(match (result) {
  value => {
    const answer = value
    answer
  },
})
class Third {}
"#,
    );
    assert_error_contains(
        r#"
annotation Marker { constructor(value: 42) {} }
@Marker(match (1) { _ => { 42; } })
class Subject {}
"#,
        "must produce a value",
    );
}

#[test]
fn annotation_equality_does_not_coerce_operands() {
    assert_ok(
        r#"
annotation Marker { constructor(value: false) {} }
annotation Opposite { constructor(value: true) {} }
const array = [1]
@Marker(1 == "1")
class First {}
@Marker(null == undefined)
class Second {}
@Marker(1 === "1")
class Third {}
@Opposite(1 != "1")
class Fourth {}
@Opposite(null !== undefined)
class Fifth {}
@Marker([1] == [1])
class Sixth {}
@Opposite(array === array)
class Seventh {}
"#,
    );
}

#[test]
fn annotation_constructor_rest_parameters_must_be_last() {
    assert_error_contains(
        r#"
annotation Marker {
  constructor(...rest: String[], value: Number) {}
}
"#,
        "rest parameters must be the last annotation constructor parameter",
    );
}

#[test]
fn annotation_constructor_required_parameters_must_precede_optional_and_default() {
    assert_error_contains(
        r#"
annotation Marker {
  constructor(value: Number = 1, required: String) {}
}
"#,
        "required annotation constructor parameters must precede optional and default parameters",
    );

    assert_error_contains(
        r#"
annotation Marker {
  constructor(value?: Number, required: String) {}
}
"#,
        "required annotation constructor parameters must precede optional and default parameters",
    );

    assert_ok(
        r#"
annotation Marker {
  constructor(required: String, optional: Number = 0, fallback: Number = 1, ...rest: Boolean[]) {}
}
"#,
    );
}

#[test]
fn annotation_arguments_bind_by_parameter_index() {
    assert_ok(
        r#"
annotation Marker {
  constructor(first: String, optional: Number = 2, fallback: Number = 3, last: String = "last") {}
}

@Marker("first", undefined, undefined, "last")
class First {}

@Marker("first", 2, undefined, "last")
class Second {}

@Marker("first", 2, 4, "last")
class Third {}
"#,
    );
}

#[test]
fn annotation_constructor_omitted_middle_parameters_require_omittable_tail() {
    assert_error_contains(
        r#"
annotation Marker {
  constructor(first: String, optional?: Number, fallback: Number = 3, last: String) {}
}

@Marker("first", 2, "last", "extra")
class Subject {}
"#,
        "required annotation constructor parameters must precede optional and default parameters",
    );
}

#[test]
fn annotation_default_and_optional_values_follow_index_binding() {
    assert_ok(
        r#"
annotation Marker {
  constructor(first: String, fallback: Number = 42, tail: String = "tail") {}
}
const fallback = 7

@Marker("value", undefined, "tail")
class First {}

@Marker("value", fallback, "tail")
class Second {}
"#,
    );

    assert_ok(
        r#"
annotation Marker {
  constructor(first: String, optional: Number = 2, tail: String = "tail") {}
}

@Marker("value", 2, "tail")
class Subject {}
"#,
    );
}

#[test]
fn annotation_rest_parameter_absorbs_trailing_arguments_as_an_array() {
    assert_ok(
        r#"
annotation Marker {
  constructor(required: String, optional: Number = 1, fallback: Number = 1, ...rest: String[]) {}
}

@Marker("value", 2, undefined, "a", "b", "c")
class First {}

@Marker("value", 1, 0, "a", "b")
class Second {}
"#,
    );

    assert_error_contains(
        r#"
annotation Marker {
  constructor(required: String, ...rest: Number[]) {}
}

@Marker("value", "bad")
class Subject {}
"#,
        "not assignable to rest parameter type",
    );
}

#[test]
fn annotation_tuple_parameters_keep_exact_length() {
    assert_ok(
        r#"
annotation Marker {
  constructor(value: [Number, String]) {}
}

@Marker([1, "two"])
class Subject {}
"#,
    );

    assert_error_contains(
        r#"
annotation Marker {
  constructor(value: [Number, String]) {}
}

@Marker([1, "two", 3])
class Subject {}
"#,
        "not assignable to parameter type",
    );

    assert_error_contains(
        r#"
annotation Marker {
  constructor(value: [Number, String]) {}
}

@Marker([1])
class Subject {}
"#,
        "not assignable to parameter type",
    );
}

#[test]
fn annotation_negative_array_indices_remain_invalid() {
    assert_error_contains(
        r#"
const values = [1, 2, 3]
annotation Marker { constructor(value: Number) {} }

@Marker(values[-1])
class Subject {}
"#,
        "non-negative integer",
    );
}

#[test]
fn nested_annotation_values_resolve_as_annotation_parameter_types() {
    assert_ok(
        r#"
annotation Header {
  constructor(value: String) {}
}

annotation Route {
  constructor(header: Header) {}
}

@Route(@Header("x"))
class Subject {}
"#,
    );

    assert_ok(
        r#"
annotation Header {
  constructor(value: String) {}
}

annotation Route {
  constructor(headers: Header[]) {}
}

@Route([@Header("x"), @Header("y")])
class Subject {}
"#,
    );
}

#[test]
fn supplied_arguments_keep_their_positions_even_with_defaults() {
    let prefix = "annotation A { constructor(n: Number = 1, tail?: String) {} }";
    for arguments in ["", "undefined", "2, undefined", r#"undefined, "tail""#] {
        assert_ok(&format!("{prefix}\n@A({arguments}) class C {{}}"));
    }
    for arguments in [r#""tail""#, r#"null"#, r#"...["tail"]"#] {
        assert_error_contains(
            &format!("{prefix}\n@A({arguments}) class C {{}}"),
            "not assignable",
        );
    }
}

#[test]
fn imported_annotation_constants_use_their_owner_and_keep_the_callers_bindings() {
    let files = [
        ProjectSource::new("dep.tsp", "const seed = 3\nexport const n = seed + 1\nexport const items = [n]\nexport const absent = null"),
        ProjectSource::new("barrel.tsp", r#"export { n, items, absent } from "./dep""#),
        ProjectSource::new(
            "main.tsp",
            r#"
import { n as answer, items, absent } from "./barrel"
import * as D from "./barrel"
const n = 9
const seed = 30
annotation A { constructor(first: 4, local: 9, second: 4, last: 9, count: 1, empty: undefined) {} }
@A(D.n, n, answer, n, items.length, absent?.length) class C {}
"#,
        ),
    ];
    let errors = project_messages(&files);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn cyclic_imported_annotation_constants_report_a_diagnostic() {
    let errors = project_messages(&[
        ProjectSource::new("a.tsp", "import { b } from \"./b\"\nexport const a = b"),
        ProjectSource::new("b.tsp", "import { a } from \"./a\"\nexport const b = a"),
        ProjectSource::new("main.tsp", "import { a } from \"./a\"\nannotation A { constructor(x: Number) {} }\n@A(a) class C {}"),
    ]);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("cyclic annotation constant")),
        "{errors:#?}"
    );
}

#[test]
fn recursive_nested_annotation_defaults_are_diagnosed() {
    assert_error_contains(
        "annotation A { constructor(next: A = @A) {} }\n@A class C {}",
        "cyclic annotation constant",
    );
}
