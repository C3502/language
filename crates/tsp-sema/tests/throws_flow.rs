//! `@Throws` and synchronous `throw` flow checks.
use tsp_diagnostics::render_all;
use tsp_sema::SemanticModel;

fn model_of(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}
fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}
fn codes(model: &SemanticModel, code: &str) -> Vec<String> {
    model
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some(code))
        .map(|d| d.message)
        .collect()
}
fn clean(source: &str) {
    let model = model_of(source);
    assert!(
        !model.has_errors(),
        "expected clean analysis:\n{}",
        render(&model)
    );
}

fn entry_symbol(model: &SemanticModel, name: &str) -> tsp_sema::SymbolId {
    model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.module == model.modules().entry && symbol.name == name)
        .unwrap_or_else(|| panic!("missing entry-module symbol `{name}`"))
        .id
}

fn throws_param_indices(model: &SemanticModel, name: &str) -> Vec<usize> {
    let ty = model
        .type_of_symbol(entry_symbol(model, name))
        .expect("callable type");
    model.callable_throws_param_indices(ty, None)
}

#[test]
fn sync_throws_are_checked() {
    clean(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function safe(): Int {
  try { return parse(); } catch (e) { return 0; }
}
function opt(): Int {
  try { throw new ParseError(); } catch (e) { return 0; }
}
"#,
    );
    let missing = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
@Throws(never)
function unsafe(): Int { return parse(); }
"#,
    );
    assert!(!codes(&missing, "E4031").is_empty(), "{}", render(&missing));
    let unannotated = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class E1 extends Error {}
@Throws(never)
function bad() { throw new E1(); }
"#,
    );
    assert!(
        !codes(&unannotated, "E4031").is_empty(),
        "{}",
        render(&unannotated)
    );
    let top = model_of(
        r#"
import { Error } from "std";
class E1 extends Error {}
throw new E1();
"#,
    );
    assert!(!codes(&top, "E4033").is_empty(), "{}", render(&top));
}

#[test]
fn async_constructor_and_hof() {
    clean(
        r#"
import { Throws, Error, Forward } from "std";
import { Promise } from "std/async";
class ParseError extends Error {}
@Throws(ParseError)
function parsePort(): Int { throw new ParseError(); }
async function load(): Promise<Int[], ParseError> {
  try { return [1].map(parsePort); } catch (e) { return []; }
}
"#,
    );
    let leak = model_of(
        r#"
import { Throws, Error, Forward } from "std";
import { Promise } from "std/async";
class ParseError extends Error {}
@Throws(ParseError)
function parsePort(): Int { throw new ParseError(); }
async function load(): Promise<Int[], never> {
  return [1].map(parsePort);
}
"#,
    );
    assert!(!codes(&leak, "E4011").is_empty(), "{}", render(&leak));
    clean(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parsePort(): Int { throw new ParseError(); }
function safe(): Int {
  try { return [1].map(parsePort)[0]; } catch (e) { return 0; }
}
"#,
    );
    let ctor = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parsePort(): Int { throw new ParseError(); }
class C {
  value = parsePort();
  @Throws(ParseError) constructor() {}
}
class D { value = parsePort(); @Throws(never) constructor() {} }
"#,
    );
    assert!(!codes(&ctor, "E4031").is_empty(), "{}", render(&ctor));
    assert_eq!(codes(&ctor, "E4031").len(), 1, "{}", render(&ctor));
}

#[test]
fn function_types_override_and_dispose() {
    clean(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface A { m(): Int; }
class Base { m(): Int { return 1; } }
class Child extends Base {
  m(): Int { return 1; }
}

"#,
    );
    let bad = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface A { m(): Int; }
class C implements A {
  @Throws(ParseError) m(): Int { throw new ParseError(); }
}
"#,
    );
    assert!(!codes(&bad, "E3014").is_empty(), "{}", render(&bad));
    let override_bad = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class Base { m(): Int { return 1; } }
class Child extends Base {
  @Throws(ParseError) m(): Int { throw new ParseError(); }
}
"#,
    );
    assert!(
        !codes(&override_bad, "E3014").is_empty(),
        "{}",
        render(&override_bad)
    );
    clean(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface IntTransform { (x: Int): Int }
@Throws(ParseError)
interface ThrowingIntTransform { (x: Int): Int }
@Throws(ParseError)
function thrower(x: Int): Int { throw new ParseError(); }
function pure(x: Int): Int { return x; }
let f: ThrowingIntTransform = thrower;
let g: ThrowingIntTransform = pure;
"#,
    );
    let covariant_bad = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface IntTransform { (x: Int): Int }
@Throws(ParseError)
interface ThrowingIntTransform { (x: Int): Int }
@Throws(ParseError)
function thrower(x: Int): Int { throw new ParseError(); }
let f: ThrowingIntTransform = thrower;
let g: IntTransform = f;
"#,
    );
    assert!(
        !codes(&covariant_bad, "E3055").is_empty(),
        "{}",
        render(&covariant_bad)
    );
    let using_bad = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class R {
  @Throws(ParseError) dispose(): void {}
}
@Throws(never)
function use() {
  using r = new R();
}
"#,
    );
    assert!(
        !codes(&using_bad, "E4031").is_empty(),
        "{}",
        render(&using_bad)
    );
    clean(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class R {
  @Throws(ParseError) dispose(): void {}
}
function use() {
  try { using r = new R(); } catch (e) {}
}
"#,
    );
}

#[test]
fn callback_throws_are_parameter_polymorphic() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class TimeoutError extends Error {}
@Throws(TimeoutError)
function timeout(): Int { throw new TimeoutError(); }
interface Thunk { (): Int }
function call(@Forward fn: Thunk): Int { return fn(); }
@Throws(TimeoutError)
function mixed(@Forward fn: Thunk): Int { return fn() + timeout(); }
function pureCall(): Int { return call((): Int => 1); }
function caughtCall(): Int {
  try { return call(parse); } catch (e) { return 0; }
}
function caughtMixed(): Int {
  try { return mixed(parse); } catch (e) { return 0; }
}
function pureMixed(): Int {
  try { return mixed((): Int => 1); } catch (e) { return 0; }
}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
"#,
    );
    assert!(
        !model.has_errors(),
        "pure and caught callbacks must be clean:\n{}",
        render(&model)
    );
    assert_eq!(throws_param_indices(&model, "call"), vec![0]);
    assert_eq!(throws_param_indices(&model, "mixed"), vec![0]);

    let missing = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface Thunk { (): Int }
function call(@Forward fn: Thunk): Int { return fn(); }
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
@Throws(never)
function unsafe(): Int { return call(parse); }
"#,
    );
    assert!(
        missing
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E4031") && d.message.contains("ParseError")),
        "forwarded callback error must reach the caller:\n{}",
        render(&missing)
    );

    let mixed_missing = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class TimeoutError extends Error {}
@Throws(TimeoutError)
function timeout(): Int { throw new TimeoutError(); }
interface Thunk { (): Int }
@Throws(TimeoutError)
function mixed(@Forward fn: Thunk): Int { return fn() + timeout(); }
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
@Throws(never)
function unsafeBoth(): Int { return mixed(parse); }
"#,
    );
    let diagnostics = mixed_missing.diagnostics();
    let messages: Vec<&str> = diagnostics
        .iter()
        .filter(|d| d.code.as_deref() == Some("E4031"))
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("TimeoutError")),
        "concrete `@Throws` type must still be required:\n{}",
        render(&mixed_missing)
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("ParseError")),
        "forwarded callback error must still be required:\n{}",
        render(&mixed_missing)
    );
}

#[test]
fn named_callable_interface_forwards_throws_parameter() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface Mapper { (value: Int): Int }
function apply(@Forward mapper: Mapper): Int { return mapper(1); }
@Throws(ParseError)
function parse(value: Int): Int { throw new ParseError(); }
function safe(): Int {
  try { return apply(parse); } catch (e) { return 0; }
}
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert_eq!(throws_param_indices(&model, "apply"), vec![0]);

    let unsafe_model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface Mapper { (value: Int): Int }
function apply(@Forward mapper: Mapper): Int { return mapper(1); }
@Throws(ParseError)
function parse(value: Int): Int { throw new ParseError(); }
@Throws(never)
function unsafe(): Int { return apply(parse); }
"#,
    );
    assert!(
        unsafe_model
            .diagnostics()
            .iter()
            .any(|d| d.code.as_deref() == Some("E4031") && d.message.contains("ParseError")),
        "named callable interface must forward callback throws:\n{}",
        render(&unsafe_model)
    );
}

#[test]
fn throws_parameter_reference_must_be_callable() {
    let model = model_of(
        r#"
import { Throws } from "std";
@Throws(x)
function bad(x: Int): Int { return x; }
"#,
    );
    assert!(
        model.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E4038")
                && diagnostic.message.contains("`@Forward`")
                && diagnostic.message.contains("`x`")
        }),
        "`@Throws(x)` must reject a parameter name and point at `@Forward`:\n{}",
        render(&model)
    );
    assert!(
        !model.has_errors()
            || !model
                .diagnostics()
                .iter()
                .any(|d| d.code.as_deref() == Some("E4031")),
        "non-callable parameter must not become a forwarded-throw slot:\n{}",
        render(&model)
    );
}

#[test]
fn lazy_iterator_does_not_forward_callback_throws() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(value: Int): Int { throw new ParseError(); }
function lazy(values: Int[]): Int {
  const mapped = values.values().map(parse);
  return 0;
}
"#,
    );
    assert!(
        !model.has_errors(),
        "lazy `Iterator.map` must not acquire the callback's throws:\n{}",
        render(&model)
    );
}

#[test]
fn function_type_and_constructor_forward_callback_throws() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface Thunk { (): Int }
interface Apply {
  (@Forward fn: Thunk): Int
}
function apply(@Forward fn: Thunk): Int { return fn(); }
class Runner {
  value: Int;
  constructor(@Forward fn: Thunk) {
    this.value = fn();
  }
}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
@Throws(never)
function unsafeType(): Int {
  const typed: Apply = apply;
  return typed(parse);
}
@Throws(never)
function unsafeConstructor(): Int {
  const runner = new Runner(parse);
  return runner.value;
}
"#,
    );
    let diagnostics = codes(&model, "E4031");
    assert_eq!(
        diagnostics.len(),
        2,
        "both an annotated function type and a constructor must forward callback throws:\n{}",
        render(&model)
    );
    assert!(
        diagnostics
            .iter()
            .all(|message| message.contains("ParseError")),
        "forwarded error must be ParseError:\n{}",
        render(&model)
    );
}

#[test]
fn generic_function_signature_interface_head_throws() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
@Throws(ParseError)
interface Try<T> { (): T }
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function safe(callback: Try<Int>): Int {
  try { return callback(); } catch (e) { return 0; }
}
@Throws(never)
function unsafe(callback: Try<Int>): Int { return callback(); }
let value: Try<Int> = parse;
"#,
    );
    let diagnostics: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4031"))
        .collect();
    assert_eq!(diagnostics.len(), 1, "{}", render(&model));
    assert!(
        diagnostics[0].message.contains("ParseError"),
        "generic interface head `@Throws` must reach callers: {}",
        diagnostics[0].message
    );
}

#[test]
fn interface_head_and_call_signature_throws_annotations_merge() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
class FormatError extends Error {}
@Throws(ParseError)
interface Task {
  @Throws(FormatError)
  (): Int
}
@Throws(never)
function unsafe(task: Task): Int { return task(); }
@Throws(ParseError, FormatError)
function covered(task: Task): Int { return task(); }
"#,
    );
    let diagnostics: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4031"))
        .collect();
    assert_eq!(diagnostics.len(), 1, "{}", render(&model));
    let message = &diagnostics[0].message;
    assert!(
        message.contains("ParseError"),
        "interface-head `@Throws` must apply to annotated call signatures: {message}"
    );
    assert!(
        message.contains("FormatError"),
        "call-signature `@Throws` must be preserved: {message}"
    );
}

#[test]
fn arrow_function_forwards_throws_parameter() {
    let model = model_of(
        r#"
import { Throws, Error, Forward } from "std";
class ParseError extends Error {}
interface Thunk { (): Int }
const run = (@Forward fn: Thunk): Int => fn();
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function safe(): Int {
  try { return run(parse); } catch (e) { return 0; }
}
@Throws(never)
function unsafe(): Int { return run(parse); }
"#,
    );
    assert_eq!(
        throws_param_indices(&model, "run"),
        vec![0],
        "`@Forward` on an arrow parameter must be recorded on the closure type:\n{}",
        render(&model)
    );
    let diagnostics: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("E4031"))
        .collect();
    assert_eq!(diagnostics.len(), 1, "{}", render(&model));
    assert!(
        diagnostics[0].message.contains("ParseError"),
        "`unsafe` must inherit `ParseError` from the arrow's forwarded parameter: {}",
        diagnostics[0].message
    );
}
