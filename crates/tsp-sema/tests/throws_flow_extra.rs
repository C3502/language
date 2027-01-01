//! Extended `@Throws` diagnostics: annotation validation, OOP members,
//! generators, overloads and nested `using` disposal.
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
fn annotation_argument_diagnostics() {
    let empty = model_of(
        r#"
import { Throws } from "std";
@Throws()
function f(): Int { return 1; }
"#,
    );
    assert!(!codes(&empty, "E4035").is_empty(), "{}", render(&empty));

    let not_error = model_of(
        r#"
import { Throws } from "std";
@Throws(Int)
function f(): Int { return 1; }
"#,
    );
    assert!(
        !codes(&not_error, "E4037").is_empty(),
        "{}",
        render(&not_error)
    );

    let async_throws = model_of(
        r#"
import { Throws, Error } from "std";
import { Promise } from "std/async";
class E extends Error {}
@Throws(E)
async function f(): Promise<Int, E> { throw new E(); }
"#,
    );
    assert!(
        !codes(&async_throws, "E4034").is_empty(),
        "{}",
        render(&async_throws)
    );

    clean(
        r#"
import { Throws, Error } from "std";
class A extends Error {}
class B extends Error {}
@Throws(A, B, A)
function f(flag: Boolean): Int {
  if (flag) { throw new A(); }
  throw new B();
}
function safe(): Int {
  try { return f(true); } catch (e) { return 0; }
}
"#,
    );
}

#[test]
fn members_and_generators() {
    clean(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
interface I {
  @Throws(E) m(): Int;
}
class C implements I {
  @Throws(E) m(): Int { throw new E(); }
  @Throws(E) get v(): Int { throw new E(); }
  @Throws(E) set v(x: Int) { throw new E(); }
}
function safe(c: C) {
  try { c.m(); c.v; c.v = 1; } catch (e) {}
}
"#,
    );
    let bad = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  @Throws(E) m(): Int { throw new E(); }
  @Throws(E) get v(): Int { throw new E(); }
  @Throws(E) set v(x: Int) { throw new E(); }
}
@Throws(never)
function unsafe(c: C) {
  c.m();
  let a = c.v;
  c.v = 2;
}
"#,
    );
    assert!(!codes(&bad, "E4031").is_empty(), "{}", render(&bad));

    clean(
        r#"
import { Throws, Error } from "std";
import type { Generator } from "std/collections";
class E extends Error {}
@Throws(E)
function* gen(): Generator<Int, void> {
  yield 1;
  throw new E();
}
function safe() {
  try { const it = gen(); it.next(); } catch (e) {}
}
"#,
    );
    let gen_bad = model_of(
        r#"
import { Throws, Error } from "std";
import type { Generator } from "std/collections";
class E extends Error {}
@Throws(E)
function* gen(): Generator<Int, void> {
  yield 1;
  throw new E();
}
@Throws(never)
function unsafe() {
  const it = gen();
  it.next();
}
"#,
    );
    assert!(!codes(&gen_bad, "E4031").is_empty(), "{}", render(&gen_bad));
}

#[test]
fn overloads_carry_independent_throws() {
    clean(
        r#"
import { Throws, Error } from "std";
class A extends Error {}
class B extends Error {}
@Throws(A)
function f(x: Int): Int;
@Throws(B)
function f(x: String): Int;
function f(x: Int | String): Int {
  throw new A();
}
function safe() {
  try { f(1); } catch (e) {}
  try { f("x"); } catch (e) {}
}
@Throws(A)
function callerA(): Int { return f(1); }
"#,
    );
    let bad = model_of(
        r#"
import { Throws, Error } from "std";
class A extends Error {}
class B extends Error {}
@Throws(A)
function f(x: Int): Int;
@Throws(B)
function f(x: String): Int;
function f(x: Int | String): Int {
  throw new A();
}
function unsafe() { f(1); }
@Throws(A)
function callerB(): Int { return f("x"); }
"#,
    );
    assert!(!codes(&bad, "E4031").is_empty(), "{}", render(&bad));
}

#[test]
fn top_level_catch_and_nested_using() {
    clean(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
@Throws(E)
function f(): Int { throw new E(); }
try { f(); } catch (e) {}
"#,
    );
    let top_call = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
@Throws(E)
function f(): Int { throw new E(); }
f();
"#,
    );
    assert!(
        !codes(&top_call, "E4033").is_empty(),
        "{}",
        render(&top_call)
    );

    let nested = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class R {
  @Throws(E) dispose(): void {}
}
@Throws(never)
function f(flag: Boolean) {
  if (flag) {
    using r = new R();
  }
}
"#,
    );
    assert!(!codes(&nested, "E4031").is_empty(), "{}", render(&nested));

    clean(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class R {
  @Throws(E) dispose(): void {}
}
function f() {
  try {
    {
      using r = new R();
    }
  } catch (e) {}
}
"#,
    );
}

#[test]
fn generic_and_qualified_annotation_types() {
    clean(
        r#"
import { Throws, Error } from "std";
class MyError<T> extends Error {}
@Throws(MyError<Int>)
function f(): Int { throw new MyError<Int>(); }
function safe() {
  try { f(); } catch (e) {}
}
"#,
    );
    let bad = model_of(
        r#"
import { Throws, Error } from "std";
class MyError<T> extends Error {}
@Throws(MyError<Int>)
function f(): Int { throw new MyError<Int>(); }
@Throws(never)
function unsafe() { f(); }
"#,
    );
    assert!(!codes(&bad, "E4031").is_empty(), "{}", render(&bad));
}

#[test]
fn qualified_annotation_type_across_modules() {
    use tsp_sema::{MemoryFs, SemanticModel};
    let fs = MemoryFs::new()
        .with(
            "/project/errors.d.tsp",
            r#"
import { Error } from "std";
export class ParseError extends Error {}
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Throws } from "std";
import * as Mod from "./errors";
@Throws(Mod.ParseError)
export function parse(): Int { throw new Mod.ParseError(); }
"#,
        )
        .with(
            "/project/main.tsp",
            r#"
import { parse } from "./lib";
try { parse(); } catch (e) {}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(
        !model.has_errors(),
        "expected clean analysis:\n{}",
        render(&model)
    );
}

#[test]
fn accessor_throws_propagate_at_property_read_and_write() {
    let throwing_getter = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  @Throws(E) get v(): Int { throw new E(); }
  set v(x: Int) {}
}
@Throws(never)
function read(c: C): Int { return c.v; }
"#,
    );
    assert!(
        !codes(&throwing_getter, "E4031").is_empty(),
        "reading a `@Throws` getter must require handling: {}",
        render(&throwing_getter)
    );

    let plain_write = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  @Throws(E) get v(): Int { throw new E(); }
  set v(x: Int) {}
}
function write(c: C): void { c.v = 1; }
function safe(c: C): Int {
  try { return c.v; } catch (e) { return 0; }
}
"#,
    );
    assert!(
        codes(&plain_write, "E4031").is_empty(),
        "a plain property write must not read a throwing getter: {}",
        render(&plain_write)
    );

    let compound = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  @Throws(E) get v(): Int { throw new E(); }
  set v(x: Int) {}
}
@Throws(never)
function bump(c: C): void { c.v += 1; }
"#,
    );
    assert!(
        !codes(&compound, "E4031").is_empty(),
        "a compound assignment reads the throwing getter: {}",
        render(&compound)
    );

    let throwing_setter = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  get v(): Int { return 0; }
  @Throws(E) set v(x: Int) { throw new E(); }
}
@Throws(never)
function write(c: C): void { c.v = 1; }
"#,
    );
    assert!(
        !codes(&throwing_setter, "E4031").is_empty(),
        "writing a `@Throws` setter must require handling: {}",
        render(&throwing_setter)
    );

    let read_only = model_of(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  get v(): Int { return 0; }
  @Throws(E) set v(x: Int) { throw new E(); }
}
function read(c: C): Int { return c.v; }
"#,
    );
    assert!(
        codes(&read_only, "E4031").is_empty(),
        "a getter read must not pick up the setter's `@Throws`: {}",
        render(&read_only)
    );

    clean(
        r#"
import { Throws, Error } from "std";
class E extends Error {}
class C {
  @Throws(E) get v(): Int { throw new E(); }
  @Throws(E) set v(x: Int) { throw new E(); }
}
function safe(c: C) {
  try { let a = c.v; c.v = 1; c.v += 1; } catch (e) {}
}
"#,
    );
}
