use std::fs;
use std::process::Command;
use tsp_sema::SemanticModel;

fn run(source: &str) -> (bool, String, String, String) {
    let model = SemanticModel::analyze_file("main.tsp", source);
    if model.has_errors() {
        return (
            false,
            String::new(),
            format!("{:#?}", model.diagnostics()),
            String::new(),
        );
    }
    let output = tsp_backend_js::compile_model(&model);
    if output.diagnostics.has_errors() {
        return (
            false,
            String::new(),
            format!("{:#?}", output.diagnostics),
            String::new(),
        );
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "cap-test-{}-{}.mjs",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    fs::write(&path, &output.code).unwrap();
    let out = Command::new("node").arg(&path).output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
        output.code,
    )
}

fn expect(source: &str, expected: &[&str]) {
    let (ok, stdout, stderr, code) = run(source);
    if !ok {
        panic!("run failed\nSTDERR: {stderr}\nDIAG/CODE:\n{code}");
    }
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines, expected, "code:\n{code}");
}

#[test]
fn basic_and_tag_and_shadow() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Console } from "std/process";
interface Logger { log(): String; }
class A implements Logger { log(): String { return "A"; } }
class B implements Logger { log(): String { return "B"; } }
@Provide const outer: Logger = new A();
@Provide("tag") const tagged: Logger = new B();
function taggedRun(): String { @Inject("tag") const l: Logger; return l.log(); }
function blockRun(): String {
  {
    @Provide const inner: Logger = new B();
    @Inject const l: Logger;
    return l.log();
  }
}
Console.info(taggedRun());
Console.info(blockRun());
"#,
        &["B", "B"],
    );
}

#[test]
fn async_concurrency_isolated() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Promise } from "std/async";
import { Console } from "std/process";
interface Logger { log(): String; }
class A implements Logger { log(): String { return "A"; } }
class B implements Logger { log(): String { return "B"; } }
async function asyncTask(): Promise<String, never> {
  @Inject const l: Logger;
  await Promise.resolve(0);
  return l.log();
}
async function run(label: String, logger: Logger): Promise<String, never> {
  @Provide const provided: Logger = logger;
  return await asyncTask();
}
async function main(): Promise<void, never> {
  const values = await Promise.all([
    run("a", new A()),
    run("b", new B())
  ]);
  Console.info(values[0]);
  Console.info(values[1]);
}
await main();
"#,
        &["A", "B"],
    );
}

#[test]
fn async_generator_inject() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Promise } from "std/async";
import { Generator } from "std/collections";
import { Console } from "std/process";
interface Logger { log(): String; }
class A implements Logger { log(): String { return "A"; } }
@Provide const logger: Logger = new A();
async function* produce(): Generator<String> {
  @Inject const l: Logger;
  await Promise.resolve(0);
  yield l.log();
}
async function main(): Promise<void, never> {
  for await (const value of produce()) {
    Console.info(value);
  }
}
await main();
"#,
        &["A"],
    );
}

#[test]
fn narrow_to_wide_function_value() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Console } from "std/process";
interface Clock { now(): Int; }
interface Logger { log(): String; }
class C implements Clock { now(): Int { return 7; } }
class L implements Logger { log(): String { return "L"; } }
@Provide const clock: Clock = new C();
@Provide const logger: Logger = new L();
@Inject(Logger)
function onlyLogger(): String {
  @Inject const l: Logger;
  return l.log();
}
@Inject(Clock, Logger)
interface StringTask {
  (): String;
}
function invoke(fn: StringTask): String {
  @Provide const c: Clock = assertClock();
  return fn();
}
function assertClock(): Clock { @Inject const c: Clock; return c; }
function call(): String {
  const wide: StringTask = onlyLogger;
  return invoke(wide);
}
Console.info(call());
"#,
        &["L"],
    );
}

#[test]
fn rest_params_not_polluted() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Console } from "std/process";
interface Logger { log(): String; }
class L implements Logger { log(): String { return "L"; } }
@Provide const logger: Logger = new L();
@Inject(Logger)
function sum(label: String, ...values: Int[]): String { @Inject const l: Logger; let total = 0; for (const v of values) { total = total + v; } return l.log() + label + total.toString(); }
Console.info(sum("x", 1, 2, 3));
"#,
        &["Lx6"],
    );
}

#[test]
fn class_field_inject_and_inheritance() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Console } from "std/process";
interface Logger { log(): String; }
class L implements Logger { log(): String { return "L"; } }
@Provide const logger: Logger = new L();
class Base {
  @Inject readonly logger: Logger;
  name(): String { return this.logger.log(); }
}
class Derived extends Base {
  value(): String { return this.name() + "!"; }
}
Console.info(new Derived().value());
"#,
        &["L!"],
    );
}

#[test]
fn array_map_callback_inject() {
    expect(
        r#"
import { Inject, Provide } from "std";
import { Console } from "std/process";
interface Logger { log(): String; }
class L implements Logger { log(): String { return "L"; } }
@Provide const logger: Logger = new L();
function main(): void {
  const xs = [1, 2, 3];
  const ys = xs.map((x: Int): String => { @Inject const l: Logger; return l.log() + x.toString(); });
  Console.info(ys.join(","));
}
main();
"#,
        &["L1,L2,L3"],
    );
}
