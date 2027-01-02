//! Optional `@Throws(...)` inference in `.tsp` implementation declarations.
use tsp_diagnostics::render_all;
use tsp_sema::{MemoryFs, SemanticModel};

fn model_of(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}

fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

fn has_code(model: &SemanticModel, code: &str) -> bool {
    model
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some(code))
}

#[test]
fn omitted_throws_are_aggregated_through_call_graph() {
    let clean = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function middle(): Int { return parse(); }
function outer(): Int { return middle(); }
try { outer(); } catch (e) {}
"#,
    );
    assert!(!clean.has_errors(), "{}", render(&clean));

    let top = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function middle(): Int { return parse(); }
function outer(): Int { return middle(); }
outer();
"#,
    );
    assert!(has_code(&top, "E4033"), "{}", render(&top));

    let locked = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
@Throws(never)
function outer(): Int { return parse(); }
"#,
    );
    assert!(has_code(&locked, "E4031"), "{}", render(&locked));

    let bounded = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class A extends Error {}
class B extends Error {}
@Throws(B)
function parse(): Int { throw new B(); }
@Throws(A)
function outer(): Int { return parse(); }
"#,
    );
    assert!(has_code(&bounded, "E4031"), "{}", render(&bounded));
}

#[test]
fn inferred_throws_respect_override_and_declaration_contracts() {
    let override_bad = model_of(
        r#"
import { Error } from "std";
class E extends Error {}
class Base { m(): Int { return 1; } }
class Child extends Base {
  m(): Int { throw new E(); }
}
"#,
    );
    assert!(
        has_code(&override_bad, "E3014"),
        "{}",
        render(&override_bad)
    );

    let interface_bad = model_of(
        r#"
import { Error } from "std";
class E extends Error {}
interface I { m(): Int; }
class Child implements I {
  m(): Int { throw new E(); }
}
"#,
    );
    assert!(
        has_code(&interface_bad, "E3014"),
        "{}",
        render(&interface_bad)
    );

    let fs = MemoryFs::new()
        .with(
            "/project/errors.d.tsp",
            r#"
import { Error } from "std";
export class ParseError extends Error {}
"#,
        )
        .with(
            "/project/lib.d.tsp",
            r#"
import { Implementation, Throws } from "std";
import { ParseError } from "./errors";
@Implementation("./lib.tsp")
@Throws(never)
export function run(): Int;
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Throws } from "std";
import { ParseError } from "./errors";
export function run(): Int { throw new ParseError(); }
"#,
        );
    let linked = SemanticModel::analyze_project("/project/lib.d.tsp", &fs);
    assert!(
        linked
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E4031")),
        "{}",
        render(&linked)
    );
}

#[test]
fn explicit_never_is_a_valid_throws_annotation() {
    let model = model_of(
        r#"
import { Throws } from "std";
@Throws(never)
function pure(): Int { return 1; }
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn constructor_and_field_initializer_throws_are_inferred() {
    let clean = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class E extends Error {}
@Throws(E)
function fail(): Int { throw new E(); }
class Explicit { value: Int = fail(); constructor() {} }
class Implicit { value: Int = fail(); }
class BodyThrow { constructor() { throw new E(); } }
@Throws(E)
function useAll(): Int {
  new Explicit();
  new Implicit();
  new BodyThrow();
  return 1;
}
"#,
    );
    assert!(!clean.has_errors(), "{}", render(&clean));

    let rejects = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class E extends Error {}
@Throws(E)
function fail(): Int { throw new E(); }
class Explicit { value: Int = fail(); constructor() {} }
class Implicit { value: Int = fail(); }
class BodyThrow { constructor() { throw new E(); } }
@Throws(never)
function rejectExplicit(): Int { new Explicit(); return 1; }
@Throws(never)
function rejectImplicit(): Int { new Implicit(); return 1; }
@Throws(never)
function rejectBody(): Int { new BodyThrow(); return 1; }
"#,
    );
    assert_eq!(
        rejects
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4031"))
            .count(),
        3,
        "{}",
        render(&rejects)
    );
}

#[test]
fn async_closures_do_not_contribute_synchronous_throws() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class E extends Error {}
function makeAsync(): Int {
  const task = async () => {
    throw new E();
  };
  return 1;
}
@Throws(never)
function pureCaller(): Int { return makeAsync(); }
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn inferred_throws_flow_through_named_callable_parameters() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class E extends Error {}
interface Mapper { (value: Int): Int }
function apply(@Forward mapper: Mapper): Int { return mapper(1); }
function parse(value: Int): Int { throw new E(); }
@Throws(never)
function unsafe(): Int { return apply(parse); }
"#,
    );
    assert!(
        has_code(&model, "E4031"),
        "inferred callback throws must reach the caller: {}",
        render(&model)
    );
}

#[test]
fn inferred_throws_substitute_generic_errors_and_generic_calls() {
    let clean = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ErrorBox<T> extends Error {}
function parse(): Int { throw new ErrorBox<Int>(); }
@Throws(ErrorBox<Int>)
function safe(): Int { return parse(); }
@Throws(Error)
function failGeneric<T>(value: T): T { throw new Error(); }
function forward<T>(value: T): T { return failGeneric(value); }
@Throws(Error)
function safeGeneric(): Int { return forward(1); }
"#,
    );
    assert!(!clean.has_errors(), "{}", render(&clean));

    let wrong_error = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ErrorBox<T> extends Error {}
function parse(): Int { throw new ErrorBox<Int>(); }
@Throws(ErrorBox<String>)
function bad(): Int { return parse(); }
"#,
    );
    assert!(has_code(&wrong_error, "E4031"), "{}", render(&wrong_error));

    let locked = model_of(
        r#"
import { Throws, Error, Forward } from "std";
@Throws(Error)
function failGeneric<T>(value: T): T { throw new Error(); }
function forward<T>(value: T): T { return failGeneric(value); }
@Throws(never)
function bad(): Int { return forward(1); }
"#,
    );
    assert!(has_code(&locked, "E4031"), "{}", render(&locked));
}

#[test]
fn linked_top_level_overload_throws_are_checked_per_overload() {
    let fs = MemoryFs::new()
        .with(
            "/project/errors.d.tsp",
            r#"
import { Error } from "std";
export class A extends Error {}
export class B extends Error {}
"#,
        )
        .with(
            "/project/lib.d.tsp",
            r#"
import { Implementation, Throws } from "std";
import { A, B } from "./errors";
@Implementation("./lib.tsp")
@Throws(A)
export function run(value: Int): Int;
@Implementation("./lib.tsp")
@Throws(B)
export function run(value: String): Int;
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Throws } from "std";
import { A, B } from "./errors";
export function run(value: Int): Int { throw new A(); }
export function run(value: String): Int { throw new B(); }
"#,
        );
    let aligned = SemanticModel::analyze_project("/project/lib.d.tsp", &fs);
    assert!(
        !aligned.has_errors(),
        "matching per-overload contracts should be accepted:\n{}",
        render(&aligned)
    );

    // Swapping `@Throws(A)` and `@Throws(B)` between the two overloads keeps
    // the union of declared errors identical to the union of implemented
    // errors, so only a per-overload comparison can catch it.
    let swapped_fs = MemoryFs::new()
        .with(
            "/project/errors.d.tsp",
            r#"
import { Error } from "std";
export class A extends Error {}
export class B extends Error {}
"#,
        )
        .with(
            "/project/lib.d.tsp",
            r#"
import { Implementation, Throws } from "std";
import { A, B } from "./errors";
@Implementation("./lib.tsp")
@Throws(B)
export function run(value: Int): Int;
@Implementation("./lib.tsp")
@Throws(A)
export function run(value: String): Int;
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Throws } from "std";
import { A, B } from "./errors";
export function run(value: Int): Int { throw new A(); }
export function run(value: String): Int { throw new B(); }
"#,
        );
    let swapped = SemanticModel::analyze_project("/project/lib.d.tsp", &swapped_fs);
    assert!(
        has_code(&swapped, "E4031"),
        "swapped per-overload throws contracts must be rejected:\n{}",
        render(&swapped)
    );
}

#[test]
fn derived_setter_must_not_exceed_inferred_base_setter_throws() {
    let accepted = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class A extends Error {}
class B extends A {}
class Base {
  set value(next: Int) { throw new A(); }
}
class Child extends Base {
  @Throws(B) set value(next: Int) { throw new B(); }
}
"#,
    );
    assert!(
        !accepted.has_errors(),
        "a narrower derived setter throws type is compatible with the inferred base setter:\n{}",
        render(&accepted)
    );

    let rejected = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class A extends Error {}
class B extends Error {}
class Base {
  set value(next: Int) { throw new A(); }
}
class Child extends Base {
  @Throws(B) set value(next: Int) { throw new B(); }
}
"#,
    );
    assert!(
        has_code(&rejected, "E3014"),
        "a derived setter exceeding the inferred base setter's throws must be rejected:\n{}",
        render(&rejected)
    );
}
