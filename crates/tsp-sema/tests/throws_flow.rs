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

#[test]
fn sync_throws_are_checked() {
    clean(
        r#"
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parse(): Int { throw new ParseError(); }
function unsafe(): Int { return parse(); }
"#,
    );
    assert!(!codes(&missing, "E4031").is_empty(), "{}", render(&missing));
    let unannotated = model_of(
        r#"
import { Error } from "std";
class E1 extends Error {}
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
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function parsePort(): Int { throw new ParseError(); }
class C {
  value = parsePort();
  @Throws(ParseError) constructor() {}
}
class D { value = parsePort(); constructor() {} }
"#,
    );
    assert!(!codes(&ctor, "E4031").is_empty(), "{}", render(&ctor));
    assert_eq!(codes(&ctor, "E4031").len(), 1, "{}", render(&ctor));
}

#[test]
fn function_types_override_and_dispose() {
    clean(
        r#"
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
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
import { Throws, Error } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function thrower(x: Int): Int { throw new ParseError(); }
function pure(x: Int): Int { return x; }
let f: @Throws(ParseError) (x: Int) => Int = thrower;
let g: @Throws(ParseError) (x: Int) => Int = pure;
"#,
    );
    let covariant_bad = model_of(
        r#"
import { Throws, Error } from "std";
class ParseError extends Error {}
@Throws(ParseError)
function thrower(x: Int): Int { throw new ParseError(); }
let f: @Throws(ParseError) (x: Int) => Int = thrower;
let g: (x: Int) => Int = f;
"#,
    );
    assert!(
        !codes(&covariant_bad, "E3055").is_empty(),
        "{}",
        render(&covariant_bad)
    );
    let using_bad = model_of(
        r#"
import { Throws, Error } from "std";
class ParseError extends Error {}
class R {
  @Throws(ParseError) dispose(): void {}
}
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
import { Throws, Error } from "std";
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
