//! Escaping effect rows (`<T with E>` / `(): R with E`).

use tsp_diagnostics::render_all;
use tsp_sema::SemanticModel;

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

fn clean(source: &str) {
    let model = model_of(source);
    assert!(
        !model.has_errors(),
        "expected clean analysis:\n{}",
        render(&model)
    );
}

/// Shared declarations for the escaping effect row fixtures: the algebraic
/// effect `Policy`, the error type `ParseError`, the capability `Logger`, and
/// the `Action` / `Box` / `LazyBox` trio that threads the row `E` through.
const PRELUDE: &str = r#"
import { Inject, Provide, Error } from "std";
import { Promise } from "std/async";
export effect Policy { allow(action: String): Boolean }
export class ParseError extends Error { constructor(message: String) { super(message) } }
export class Logger { log(msg: String): Int { return 0 } }
export interface Action<T with E> { (): T with E }
export interface Box<T with E> { run(): T with E }
export class LazyBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T with E { return this.fn() }
}
"#;

fn prelude_with(tail: &str) -> String {
    format!("{PRELUDE}\n{tail}")
}

#[test]
fn pure_instantiation_is_pure() {
    clean(&prelude_with(
        r#"
const pureBox: Box<Int> = new LazyBox(() => 42)
const a = pureBox.run()
const pureExplicit: Box<Int> = new LazyBox<Int>(() => 42)
const b = pureExplicit.run()
"#,
    ));
}

#[test]
fn effect_instantiation_requires_handler() {
    let missing = model_of(&prelude_with(
        r#"
const policyBox: Box<Int with Policy> = new LazyBox(() => {
  @Inject const policy: Policy
  return policy.allow("save") ? 1 : 0
})
const b = policyBox.run()
"#,
    ));
    assert!(has_code(&missing, "E4070"), "{}", render(&missing));

    clean(&prelude_with(
        r#"
const policyBox: Box<Int with Policy> = new LazyBox(() => {
  @Inject const policy: Policy
  return policy.allow("save") ? 1 : 0
})
const b = try {
  policyBox.run()
} catch (Policy.allow(_), ctx) {
  ctx.resume(true)
}
"#,
    ));
}

#[test]
fn error_instantiation_requires_catch() {
    let missing = model_of(&prelude_with(
        r#"
const errBox: Box<Int with ParseError> = new LazyBox(() => {
  const flag = true
  if (flag) { throw new ParseError("x") }
  return 1
})
const b = errBox.run()
"#,
    ));
    assert!(has_code(&missing, "E4033"), "{}", render(&missing));

    clean(&prelude_with(
        r#"
const errBox: Box<Int with ParseError> = new LazyBox(() => {
  const flag = true
  if (flag) { throw new ParseError("x") }
  return 1
})
const b = try {
  errBox.run()
} catch ((e: ParseError)) {
  0
}
"#,
    ));
}

#[test]
fn multi_effect_instantiation_requires_every_handler() {
    let missing = model_of(&prelude_with(
        r#"
const multi: Box<Int with Policy, ParseError> = new LazyBox(() => {
  @Inject const p: Policy
  const flag = true
  if (flag) { throw new ParseError("x") }
  return p.allow("a") ? 1 : 0
})
const b = multi.run()
"#,
    ));
    assert!(has_code(&missing, "E4033"), "{}", render(&missing));
    assert!(has_code(&missing, "E4070"), "{}", render(&missing));

    clean(&prelude_with(
        r#"
const multi: Box<Int with Policy, ParseError> = new LazyBox(() => {
  @Inject const p: Policy
  const flag = true
  if (flag) { throw new ParseError("x") }
  return p.allow("a") ? 1 : 0
})
const b = try {
  multi.run()
} catch ((e: ParseError)) {
  0
} catch (Policy.allow(_), ctx) {
  ctx.resume(true)
}
"#,
    ));
}

#[test]
fn inference_from_arrow_captures_injected_effects() {
    let missing = model_of(&prelude_with(
        r#"
const inferred = new LazyBox(() => {
  @Inject const p: Policy
  return p.allow("a") ? 1 : 0
})
const x: Int = inferred.run()
"#,
    ));
    assert!(has_code(&missing, "E4070"), "{}", render(&missing));

    clean(&prelude_with(
        r#"
const inferred = new LazyBox(() => {
  @Inject const p: Policy
  return p.allow("a") ? 1 : 0
})
const x: Int = try {
  inferred.run()
} catch (Policy.allow(_), ctx) {
  ctx.resume(true)
}
"#,
    ));

    clean(&prelude_with(
        r#"
const inferredLogger = new LazyBox(() => {
  @Inject const l: Logger
  l.log("hi")
  return 1
})
@Provide const logger: Logger = new Logger()
const y: Int = inferredLogger.run()
"#,
    ));
}

#[test]
fn inference_from_arrow_captures_thrown_errors() {
    let missing = model_of(&prelude_with(
        r#"
const inferred = new LazyBox(() => {
  const flag = true
  if (flag) { throw new ParseError("x") }
  return 1
})
const v = inferred.run()
"#,
    ));
    assert!(has_code(&missing, "E4033"), "{}", render(&missing));

    clean(&prelude_with(
        r#"
const inferred = new LazyBox(() => {
  const flag = true
  if (flag) { throw new ParseError("x") }
  return 1
})
const v = try {
  inferred.run()
} catch ((e: ParseError)) {
  0
}
"#,
    ));
}

#[test]
fn calling_an_effectful_box_inside_a_function_without_with_reports_undeclared_row() {
    let model = model_of(&prelude_with(
        r#"
export class BadBox<T with E> implements Box<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  run(): T { return this.fn() }
}
"#,
    ));
    assert!(has_code(&model, "E4076"), "{}", render(&model));
}

#[test]
fn effect_row_parameter_cannot_be_used_as_data_type() {
    let model = model_of(
        r#"
import { Inject } from "std";
export interface Box<T with E> { f(): E }
"#,
    );
    assert!(has_code(&model, "E4042"), "{}", render(&model));
}

#[test]
fn invalid_with_items_are_rejected() {
    let literal = model_of(
        r#"
import { Inject } from "std";
export effect Policy { allow(action: String): Boolean }
export interface Box<T with E> { run(): T with E }
export function f(x: Box<Int with "x">): Int { return 0 }
"#,
    );
    assert!(has_code(&literal, "E4042"), "{}", render(&literal));

    let array = model_of(
        r#"
import { Inject } from "std";
export interface Box<T with E> { run(): T with E }
export function f(x: Box<Int with String[]>): Int { return 0 }
"#,
    );
    assert!(has_code(&array, "E4042"), "{}", render(&array));

    let union = model_of(
        r#"
import { Inject } from "std";
export effect Policy { allow(action: String): Boolean }
export interface Box<T with E> { run(): T with E }
export function f(x: Box<Int with Policy | Int>): Int { return 0 }
"#,
    );
    assert!(has_code(&union, "E4042"), "{}", render(&union));
}

#[test]
fn multiple_row_parameters_map_positionally() {
    clean(&prelude_with(
        r#"
export interface Action2<T with E1, E2> { (): T with E1, E2 }
export interface Box2<T with E1, E2> { run(): T with E1, E2 }
export class LazyBox2<T with E1, E2> implements Box2<T with E1, E2> {
  private fn: Action2<T with E1, E2>
  constructor(fn: Action2<T with E1, E2>) { this.fn = fn }
  run(): T with E1, E2 { return this.fn() }
}
const pure2: Box2<Int> = new LazyBox2(() => 42)
const pureValue: Int = pure2.run()
export function use(b: Box2<Int with Policy, ParseError>): Int {
  return try {
    b.run()
  } catch ((e: ParseError)) {
    0
  } catch (Policy.allow(_), ctx) {
    ctx.resume(true)
  }
}
"#,
    ));

    let missing = model_of(&prelude_with(
        r#"
export interface Action2<T with E1, E2> { (): T with E1, E2 }
export interface Box2<T with E1, E2> { run(): T with E1, E2 }
export class LazyBox2<T with E1, E2> implements Box2<T with E1, E2> {
  private fn: Action2<T with E1, E2>
  constructor(fn: Action2<T with E1, E2>) { this.fn = fn }
  run(): T with E1, E2 { return this.fn() }
}
const box: Box2<Int with Policy, ParseError> = new LazyBox2(() => {
  @Inject const p: Policy
  const flag = true
  if (flag) { throw new ParseError("x") }
  return p.allow("a") ? 1 : 0
})
const v = box.run()
"#,
    ));
    assert!(has_code(&missing, "E4033"), "{}", render(&missing));
    assert!(has_code(&missing, "E4070"), "{}", render(&missing));
}

#[test]
fn callable_row_variables_are_checked_for_subset_assignability() {
    clean(&prelude_with(
        r#"
export function up<T with E>(a: Action<T>): Action<T with E> { return a }
"#,
    ));

    let down = model_of(&prelude_with(
        r#"
export function down<T with E>(a: Action<T with E>): Action<T> { return a }
"#,
    ));
    assert!(has_code(&down, "E3055"), "{}", render(&down));
}

#[test]
fn nominal_effect_row_arguments_are_not_interchangeable() {
    let widen = model_of(&prelude_with(
        r#"
function acceptsPure(b: Box<Int>): Int { return b.run() }
export function widen(b: Box<Int with Policy>): Int { return acceptsPure(b) }
"#,
    ));
    assert!(has_code(&widen, "E3055"), "{}", render(&widen));

    let narrow = model_of(&prelude_with(
        r#"
function acceptsMore(b: Box<Int with Policy, Logger>): Int { return b.run() }
export function narrow(b: Box<Int with Policy>): Int { return acceptsMore(b) }
"#,
    ));
    assert!(has_code(&narrow, "E3055"), "{}", render(&narrow));
}

#[test]
fn async_effect_rows_fold_throws_into_promise_rejection() {
    clean(&prelude_with(
        r#"
export interface AsyncBox<T with E> { run(): Promise<T> with E }
export class AsyncLazyBox<T with E> implements AsyncBox<T with E> {
  private fn: Action<T with E>
  constructor(fn: Action<T with E>) { this.fn = fn }
  async run(): Promise<T> with E { return this.fn() }
}
async function runIt<T with E>(fn: Action<T with E>): Promise<T> with E { return fn() }
export function probe(ab: AsyncBox<Int with ParseError>): Promise<Int, ParseError> { return ab.run() }
export function viaClass(ab: AsyncLazyBox<Int with ParseError>): Promise<Int, ParseError> { return ab.run() }
"#,
    ));

    let bad = model_of(&prelude_with(
        r#"
export interface AsyncBox<T with E> { run(): Promise<T> with E }
export function bad(ab: AsyncBox<Int with ParseError>): Promise<Int> { return ab.run() }
"#,
    ));
    assert!(has_code(&bad, "E3055"), "{}", render(&bad));
}
