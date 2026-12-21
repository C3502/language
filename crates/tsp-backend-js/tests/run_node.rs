use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_backend_js::{emit_module, emit_project};

fn run_node(javascript: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-backend-js-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let output = Command::new("node").arg(&file).output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("node was not found, but TSP_REQUIRE_NODE is set");
            }
            eprintln!("skipping node integration assertion: node was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn emit(source: &str) -> String {
    emit_module(source, std::path::Path::new("test.tsp")).unwrap_or_else(|diagnostics| {
        panic!("emission failed for source:\n{source}\ndiagnostics: {diagnostics:#?}")
    })
}

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(normalize(&stdout), normalize(expected));
}

fn run_tsh(source: &str) -> String {
    emit(&format!(
        "import {{ Console }} from \"std/process\"\n\n{source}"
    ))
}

fn assert_run(source: &str, expected: &str) {
    let javascript = run_tsh(source);
    assert_node_stdout(&javascript, expected);
}

#[test]
fn runs_generated_module_with_node() {
    let source = r#"import { Console } from "std/process"

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("hello.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn dispatches_top_level_function_overloads_without_shadowing() {
    assert_run(
        r#"
function pick(value: Int): String {
  return "int"
}

function pick(value: String): String {
  return "string"
}

Console.log(pick(1))
Console.log(pick("a"))
"#,
        "int\nstring\n",
    );
}

#[test]
fn exports_the_overload_dispatcher_once() {
    let javascript = emit(
        r#"
export function pick(value: Int): String {
  return "int"
}

function pick(value: String): String {
  return "string"
}
"#,
    );
    assert!(
        javascript.contains("export function pick(...args)"),
        "dispatcher should be the exported binding:\n{javascript}"
    );
    assert!(
        !javascript.contains("export function pick__tsp_overload_"),
        "implementations must stay private:\n{javascript}"
    );
}

#[test]
fn supports_standard_library_alias_and_namespace_imports() {
    let source = r#"import { Console as Log } from "std/process"
import * as Process from "std/process"
import * as Standard from "std"

Log.log(Process.Console === Log, Standard.Int.getMaxValue().toString())
"#;
    let javascript = emit_module(source, std::path::Path::new("std-imports.tsp"))
        .expect("standard-library aliases should emit");
    assert_node_stdout(&javascript, "true 9223372036854775807\n");
}

#[test]
fn runs_hello_world_when_globals_are_shadowed() {
    let source = r#"import { Console } from "std/process"

const Object: Int = 1
const String: Int = 2
const process: Int = 3

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("shadowed.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn runs_when_the_stdout_alias_is_shadowed() {
    let source = r#"import { Console } from "std/process"

const __tsp_stdout: Int = 1

Console.log("Hello, world!")
"#;
    let javascript =
        emit_module(source, std::path::Path::new("alias.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "Hello, world!\n");
}

#[test]
fn runs_when_undefined_is_shadowed() {
    let source = r#"import { Console } from "std/process"

const undefined: Int = 1

Console.log(undefined === undefined)
"#;
    let javascript = emit_module(source, std::path::Path::new("undefined.tsp"))
        .expect("emission should succeed");

    assert_node_stdout(&javascript, "true\n");
}

#[test]
fn runs_statements_that_begin_with_asi_hazards() {
    let source = r#"import { Console } from "std/process"

Console.log("ok");
(1 + 2)
"#;
    let javascript =
        emit_module(source, std::path::Path::new("asi.tsp")).expect("emission should succeed");

    assert_node_stdout(&javascript, "ok\n");
}

#[test]
fn runs_all_control_flow_statements() {
    assert_run(
        r#"
let total = 0
let i = 0
while (i < 5) {
  i += 1
  if (i === 2) { continue }
  if (i === 5) { break }
  total += i
}
do {
  total += 10
} while (false)
for (let j = 0; j < 3; j += 1) {
  total += j
}
let listed = ""
for (const value of [1, 2, 3]) {
  listed = listed + value
}
let chars = ""
for (const character of "ab") {
  chars = chars + character
}
let keys = ""
for (const key in ["x", "y"]) {
  keys = keys + key
}
Console.log(total + ":" + listed + ":" + chars + ":" + keys)
"#,
        "21:123:ab:01\n",
    );
}

#[test]
fn runs_classes_inheritance_defaults_and_callable_construction() {
    assert_run(
        r#"
interface Named {
  name(): String
  label(): String {
    return "[" + this.name() + "]"
  }
}

class Base implements Named {
  static count: Int = 0
  value: Int = 1
  constructor(public id: Int) {
    Base.count += 1
  }
  name(): String {
    return "base" + this.id
  }
  get doubled(): Int {
    return this.value * 2
  }
  set doubled(next: Int) {
    this.value = next / 2
  }
  greet(): String {
    return "hi"
  }
}

class Child extends Base {
  constructor(id: Int, public extra: Int) {
    super(id)
  }
  greet(): String {
    return super.greet() + "!"
  }
  label(): String {
    return "custom"
  }
}

const a = new Base(1)
const b = Child(2, 7)
const c = new Child(3, 8)
b.doubled = 20
Console.log(
  a.label() + "|" + b.label() + "|" + b.greet() + "|" + b.id + "|" +
  b.extra + "|" + b.doubled + "|" + (b instanceof Base) + "|" + (b instanceof Child) + "|" +
  Base.count + "|" + c.id
)
"#,
        "[base1]|custom|hi!|2|7|20|true|true|3|3\n",
    );
}

#[test]
fn binds_extracted_instance_methods_and_reuses_the_reference() {
    assert_run(
        r#"
class Counter {
  value: Int = 0
  increment(): void {
    this.value += 1
  }
}

const counter = new Counter()
const first = counter.increment
const second = counter.increment
first()
Console.log(counter.value + ":" + (first === second).toString())
"#,
        "1:true\n",
    );
}

#[test]
fn binds_interface_default_methods_per_instance_and_keeps_each_method_identity() {
    assert_run(
        r#"
interface Labelled {
  label(): String {
    return this.prefix
  }
}

class Item implements Labelled {
  constructor(public prefix: String) {}
}

const first = new Item("first")
const second = new Item("second")
const firstLabel = first.label
const sameFirstLabel = first.label
const secondLabel = second.label
Console.log(
  firstLabel() + ":" + (firstLabel === sameFirstLabel).toString() + ":" +
  (firstLabel === secondLabel).toString()
)
"#,
        "first:true:false\n",
    );
}

#[test]
fn refreshes_a_cached_binding_when_an_instance_method_changes() {
    assert_run(
        r#"
class Counter {
  increment(): String {
    return "class"
  }
}

const counter = new Counter()
const original = counter.increment
counter.increment = () => "replacement"
const replacement = counter.increment
Console.log(
  original() + ":" + replacement() + ":" + (original === replacement).toString()
)
"#,
        "class:replacement:false\n",
    );
}

#[test]
fn evaluates_an_optional_method_receiver_once_during_extraction() {
    assert_run(
        r#"
class Counter {
  increment(): String {
    return "ok"
  }
}

let calls = 0
function make(): Counter {
  calls += 1
  return new Counter()
}

const increment = make()?.increment
Console.log(calls.toString() + ":" + increment())
"#,
        "1:ok\n",
    );
}

#[test]
fn runs_classes_with_implicit_protected_super_and_private_factories() {
    assert_run(
        r#"
class Base {
  protected constructor() {}

  label(): String {
    return "base"
  }
}

class Child extends Base {
  label(): String {
    return super.label() + "-child"
  }
}

class PrivateBox {
  private constructor(public value: Int) {}

  static create(value: Int): PrivateBox {
    return new PrivateBox(value)
  }
}

const child = new Child()
const box = PrivateBox.create(7)
Console.log(child.label() + "|" + box.value)
"#,
        "base-child|7\n",
    );
}

#[test]
fn runs_constant_and_tagged_enums() {
    assert_run(
        r#"
enum Color { Red, Green, Blue }
enum Direction { Up = 10, Down, Left = "left" }
enum Option {
  Some(value: Int),
  None(),
}
function describe(option: Option): String {
  return match (option) {
    Option.Some(value) if (value > 10) => "big:" + value,
    Option.Some(value) => "some:" + value,
    Option.None() => "none",
  }
}
function colorName(color: Color): String {
  return match (color) {
    Color.Red => "red",
    Color.Green => "green",
    _ => "other",
  }
}
const option = Option.Some(12)
Console.log(
  Color.Red + "," + Color.Blue + "," + Direction.Up + "," + Direction.Down + "," +
  Direction.Left + "|" + describe(option) + "|" + describe(Option.Some(3)) + "|" +
  describe(Option.None()) + "|" + colorName(Color.Green) + "|" + option.value
)
"#,
        "0,2,10,11,left|big:12|some:3|none|green|12\n",
    );
}

#[test]
fn runs_namespaces_and_merged_namespace_members() {
    assert_run(
        r#"
namespace Geometry {
  export const unit = 1
  export function double(value: Int): Int {
    return value * 2
  }
  const hidden = 5
  export namespace Inner {
    export const factor = 3
    export function scaled(value: Int): Int {
      return value * factor + hidden
    }
  }
}
namespace Geometry {
  export let counter = 4
}
namespace Network.Http {
  export function port(): Int {
    return 8080
  }
}
class Config {
  timeout: Int = 5000
}
namespace Config {
  export function make(): Config {
    return new Config()
  }
}
Geometry.counter = 10
Console.log(
  Geometry.unit + "|" + Geometry.double(4) + "|" + Geometry.Inner.factor + "|" +
  Geometry.Inner.scaled(2) + "|" + Geometry.counter + "|" + Network.Http.port() + "|" +
  Config.make().timeout
)
"#,
        "1|8|3|11|10|8080|5000\n",
    );
}

#[test]
fn runs_generators_and_custom_iterables() {
    assert_run(
        r#"import { IteratorResult } from "std/collections"

function* values(): Generator<Int> {
  yield 1
  yield match (true) {
    true => { yield 2 },
    false => 0,
  }
  yield* [3, 4]
  return 99
}
let text = ""
for (const value of values()) {
  text = text + value
}
class Counter {
  current: Int = 0
  iterator(): Counter {
    return this
  }
  next(): IteratorResult<Int> {
    this.current += 1
    if (this.current <= 3) {
      return IteratorResult.Yield(this.current)
    }
    return IteratorResult.Done(0)
  }
}
let custom = ""
for (const value of new Counter()) {
  custom = custom + value
}
const generator = values()
const first = generator.next()
const second = generator.next()
const summary = text + "|" + custom + "|" + first.value + "|" + second.value
Console.log(summary)
"#,
        "1234|123|1|2\n",
    );
}

#[test]
fn runs_match_patterns_and_expressions() {
    assert_run(
        r#"
enum Result {
  Ok(value: Int),
  Err(message: String),
}
class Animal {}
class Dog extends Animal {}
function classify(value: unknown): String {
  return match (value) {
    0 => "zero",
    -1 => "minus",
    "hi" => "greet",
    true => "yes",
    null => "null",
    undefined => "undef",
    NaN => "nan",
    Infinity => "inf",
    -Infinity => "ninf",
    10 => "big",
    [1, second, ...rest] => "array:" + second + ":" + rest[0],
    Result.Ok(payload) => "ok:" + payload,
    Result.Err(message) => "err:" + message,
    (dog: Dog) if (true) => "dog",
    (animal: Animal) if (true) => "animal",
    ((n: Int) || (n: String)) if (true) => "numstr:" + n,
    _ => "other",
  }
}
let evaluations = 0
function subject(): Int {
  evaluations += 1
  return 2
}
const matched = match (subject()) {
  2 => "two",
  _ => "no",
}
Console.log(
  classify(0) + "," + classify(-1) + "," + classify("hi") + "," + classify(true) + "," +
  classify(null) + "," + classify(undefined) + "," + classify(NaN) + "," +
  classify(Infinity) + "," + classify(-Infinity) + "," + classify(10) + "," +
  classify([1, 2, 3]) + "," + classify(Result.Ok(5)) + "," +
  classify(Result.Err("bad")) + "," + classify(new Dog()) + "," +
  classify(new Animal()) + "," + classify(7) + "," + matched + ":" + evaluations
)
"#,
        "zero,minus,greet,yes,null,undef,nan,inf,ninf,big,array:2:3,ok:5,err:bad,dog,animal,numstr:7,two:1\n",
    );
}

#[test]
fn runs_using_and_await_using_cleanup() {
    assert_run(
        r#"
class Resource {
  constructor(public name: String) {}
  dispose(): void {
    Console.log("dispose:" + this.name)
  }
}
function body(): void {
  using outer = new Resource("outer")
  using inner = new Resource("inner")
  using nothing = null
  Console.log("body")
}
function early(): Int {
  using resource = new Resource("early")
  return 42
}
function loop(): void {
  for (let i = 0; i < 3; i += 1) {
    using item = new Resource("loop" + i)
    if (i === 1) { continue }
    if (i === 2) { break }
    Console.log("iter" + i)
  }
}
async function asyncBody(): Promise<void> {
  await using resource = new AsyncResource("async")
  Console.log("before await done")
}
class AsyncResource {
  constructor(public name: String) {}
  async dispose(): Promise<void> {
    Console.log("async-dispose:" + this.name)
  }
}
body()
early()
loop()
await asyncBody()
"#,
        "body\ndispose:inner\ndispose:outer\ndispose:early\niter0\ndispose:loop0\ndispose:loop1\ndispose:loop2\nbefore await done\nasync-dispose:async\n",
    );
}

#[test]
fn runs_try_catch_finally_with_typed_guards_and_rethrow() {
    assert_run(
        r#"
function boom(): Int {
  const notCallable: Int = 1
  return notCallable()
}
function guarded(flag: Boolean): String {
  try {
    return boom()
  } catch (error: RangeError) {
    return "range"
  } catch (error: TypeError) if (flag) {
    return "type-guard:" + error.name
  } catch (error: TypeError) {
    return "type-plain"
  } catch {
    return "other"
  } finally {
    Console.log("finally")
  }
}
function fallback(): String {
  try {
    boom()
  } catch (error: Error) if (false) {
    return "never"
  } catch (error: Error) {
    return "caught:" + error.name
  }
}
Console.log(guarded(true) + "|" + guarded(false) + "|" + fallback())
"#,
        "finally\nfinally\ntype-guard:TypeError|type-plain|caught:TypeError\n",
    );
}

#[test]
fn runs_async_await_and_for_await_of() {
    assert_run(
        r#"
async function load(value: Int): Promise<Int> {
  return value * 2
}
async function collect(): Promise<String> {
  let total = 0
  for await (const value of [load(1), load(2), load(3)]) {
    total += value
  }
  const arrow = async (value: Int) => value + 1
  const result = await arrow(total)
  return "total=" + result
}
await asyncFunction()
async function asyncFunction(): Promise<void> {
  Console.log(await collect())
}
"#,
        "total=13\n",
    );
}

#[test]
fn runs_functions_destructuring_spread_closures_and_operators() {
    let tick = '\u{60}';
    let interpolation = format!("{}{}name{}", '$', '{', '}');
    let template_source = format!(
        "let name = \"TSP\"\nconst greeting = {tick}Hello, {interpolation}!{tick}\nConsole.log(greeting)\n"
    );
    let javascript = run_tsh(
        r#"
function apply(value: Int, callback): Int {
  return callback(value)
}
function collect(first, second = 5, ...rest): String {
  return first + ":" + second + ":" + rest.length
}
function destructured([a, , b = 9, ...rest]): String {
  return a + ":" + b + ":" + rest[0]
}
function makeAdder(base: Int) {
  return (value: Int) => base + value
}
const doubled = apply(4, (value) => value * 2)
const trailing = apply(8) { return 8 + 1 }
const trailing2 = apply(8) { 8 + 2 }
let array = [1, 2, 3]
const copied = [0, ...array, 4]
const sum = (a, b) => a + b
const spreadTotal = sum(...[6, 7])
const optional = null
const maybe = optional?.value
const absent = optional?.[0]
const fallback = optional?.method?.()
let assigned = null
assigned ??= 12
let bit = ~5
let power = 2 ** 3
bit <<= 1
Console.log(
  doubled + "|" + trailing + "|" + trailing2 + "|" + collect(1) + "|" + collect(1, 2, 3, 4) + "|" +
  destructured([1, 2, 3, 4]) + "|" + makeAdder(10)(5) + "|" + copied.length + "|" +
  copied[1] + ":" + copied[4] + "|" + spreadTotal + "|" + maybe + "|" + absent + "|" +
  fallback + "|" + assigned + "|" + bit + "|" + power
)
"#,
    );
    assert_node_stdout(
        &javascript,
        "8|9|10|1:5:0|1:2:2|1:3:4|15|5|1:4|13|undefined|undefined|undefined|12|-12|8\n",
    );

    let template_js = format!("import {{ Console }} from \"std/process\"\n\n{template_source}");
    let emitted = emit(&template_js);
    assert_node_stdout(&emitted, "Hello, TSP!\n");
}

#[test]
fn runs_runtime_type_checks_casts_and_traps() {
    assert_run(
        r#"
class Base {}
class Child extends Base {}
function isBase(value: unknown): Boolean {
  return value instanceof Base
}
function castString(value: unknown): String {
  return value as String
}
const value = castString("ok")
Console.log(value + "|" + isBase(new Child()) + "|" + isBase("x"))
"#,
        "ok|true|false\n",
    );

    let javascript = run_tsh("const values = [1, 2]\nConsole.log(values[5])\n");
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "out-of-bounds read must fail");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("index out of bounds"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let javascript = run_tsh(
        r#"
function castString(value: unknown): String {
  return value as String
}
castString(1)
"#,
    );
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "failed cast must fail");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cast to String failed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let javascript = run_tsh(
        r#"
try {
  const values = [1]
  const value = values[3]
} catch (error: Error) {
  Console.log("must not catch trap")
}
Console.log("after")
"#,
    );
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "trap must bypass catch");
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("must not catch trap"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn runs_bundled_multi_file_projects() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "tsp-backend-js-project-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create dir");
    let files = [
        (
            "base.tsp",
            "export class Base { constructor(public id: Int) {} label(): String { return \"base\" + this.id } }\n",
        ),
        (
            "lib.tsp",
            "import { Base } from \"./base\"\nimport type { Named } from \"./types\"\nexport interface Tagged { tag(): String { return \"tag\" } }\nexport enum Color { Red = 1, Blue = 2 }\nexport class Counter extends Base implements Tagged { constructor(id: Int) { super(id) } bump(): Int { return this.id + Color.Blue } }\nexport function add(a: Int, b: Int): Int { return a + b }\nexport default function greet(): String { return \"hi\" }\n",
        ),
        (
            "types.tsp",
            "export interface Named { name(): String }\n",
        ),
        (
            "mod.tsp",
            "export const value: Int = 10\nexport function twice(n: Int): Int { return n * 2 }\n",
        ),
        (
            "reexport.tsp",
            "export { value as renamed } from \"./mod\"\nexport * from \"./mod\"\nexport * as ns from \"./lib\"\nexport * from \"./lib\"\nexport const extra: Int = 1\n",
        ),
        (
            "main.tsp",
            "import { Console } from \"std/process\"\nimport { add, Counter, Color } from \"./lib\"\nimport greet from \"./lib\"\nimport { renamed, twice } from \"./reexport\"\nimport * as M from \"./mod\"\nimport { ns } from \"./reexport\"\nconst counter = new Counter(3)\nConsole.log(add(1, 2) + \"|\" + counter.label() + \"|\" + counter.bump() + \"|\" + counter.tag() + \"|\" + greet() + \"|\" + renamed + \"|\" + twice(4) + \"|\" + M.value + \"|\" + Color.Blue + \"|\" + ns.Color.Blue)\n",
        ),
    ];
    for (name, source) in files {
        std::fs::write(dir.join(name), source).expect("write fixture");
    }
    let javascript = emit_project(&dir, "main.tsp").unwrap_or_else(|diagnostics| {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("project emission failed: {diagnostics:#?}");
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert_node_stdout(&javascript, "3|base3|5|tag|hi|10|8|10|2|2\n");
}

#[test]
fn runs_dynamic_import_of_a_module_only_referenced_dynamically() {
    let dir = std::env::temp_dir().join(format!(
        "tsp-backend-js-dynamic-import-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create fixture directory");
    std::fs::write(
        dir.join("lazy.tsp"),
        "export const value: Int = 7\nexport function greet(name: String): String { return \"hi \" + name }\n",
    )
    .expect("write lazy module");
    std::fs::write(
        dir.join("main.tsp"),
        concat!(
            "import { Console } from \"std/process\"\n",
            "import { Promise } from \"std/async\"\n",
            "async function main(): Promise<void, Error> {\n",
            "  const lazy = await import(\"./\" + \"lazy\")\n",
            "  Console.log(lazy.value.toString() + \"|\" + lazy.greet(\"tsp\"))\n",
            "}\n",
            "main()\n",
        ),
    )
    .expect("write main module");
    let javascript = emit_project(&dir, "main.tsp").unwrap_or_else(|diagnostics| {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("project emission failed: {diagnostics:#?}");
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert_node_stdout(&javascript, "7|hi tsp\n");
}

#[test]
fn runs_operator_overloading_protocols() {
    assert_run(
        r#"
import { Ordering } from "std/operator"
import type { Addition, Equatable, Comparable, IndexReadable, IndexWritable, Negation } from "std/operator"

class Vec implements Addition<Vec, Vec>, Equatable<Vec>, Comparable<Vec>, IndexReadable<Int, Int>, IndexWritable<Int, Int>, Negation<Vec> {
  constructor(public x: Int, public y: Int) {}
  add(other: Vec): Vec { return new Vec(this.x + other.x, this.y + other.y) }
  equals(other: Vec): Boolean { return this.x === other.x && this.y === other.y }
  compareTo(other: Vec): Ordering { if (this.x < other.x) return Ordering.Less; if (this.x > other.x) return Ordering.Greater; return Ordering.Equal }
  get(index: Int): Int { return index === 0 ? this.x : this.y }
  set(index: Int, value: Int): void { if (index === 0) { this.x = value } else { this.y = value } }
  negate(): Vec { return new Vec(-this.x, -this.y) }
}

let a = new Vec(1, 2)
let b = new Vec(3, 4)
const sum = a + b
const neg = -a
a += b
const neq = a !== b
const less = new Vec(1, 0) < new Vec(2, 0)
const le = new Vec(1, 0) <= new Vec(1, 0)
const gt = new Vec(3, 0) > new Vec(2, 0)
const eq = new Vec(1, 2) === new Vec(1, 2)
a[0] = 9
Console.log(sum.x + ":" + sum.y + "|" + neg.x + "|" + a.x + ":" + a.y + "|" + neq + "|" + less + "|" + le + "|" + gt + "|" + eq + "|" + a.get(0) + "|" + a[0])
"#,
        "4:6|-1|9:6|true|true|true|true|true|9|9\n",
    );
}

#[test]
fn runs_core_std_primitive_protocols_string_statics_and_error_fields() {
    assert_run(
        r#"
import { Error } from "std"
import type { Array } from "std/collections"

class Template implements String.RawTemplate {
  raw: Array<String>
  constructor(raw: Array<String>) { this.raw = raw }
}

Console.log(
  (7).add(2).toString() + "|" +
  (7).subtract(2).toString() + "|" +
  (7).multiply(2).toString() + "|" +
  (7).divide(2).toString() + "|" +
  (7).remainder(2).toString() + "|" +
  (2).exponentiate(3).toString()
)
Console.log(
  (7).bitwiseAnd(3).toString() + "|" +
  (7).bitwiseOr(8).toString() + "|" +
  (7).bitwiseXor(3).toString() + "|" +
  (1).leftShift(3).toString() + "|" +
  (8).rightShift(2).toString() + "|" +
  (-1).unsignedRightShift(1).toString() + "|" +
  (7).positive().toString() + "|" +
  (-7).negate().toString() + "|" +
  (7).bitwiseNot().toString()
)
Console.log(
  ((7).equals(7)).toString() + "|" +
  ((7).equals(8)).toString() + "|" +
  (7).compareTo(8).toString() + "|" +
  (8).compareTo(7).toString() + "|" +
  (7).compareTo(7).toString() + "|" +
  (7).hashCode().toString()
)
Console.log(
  (1.5).add(0.5).toString() + "|" +
  (1.5).subtract(0.5).toString() + "|" +
  (1.5).multiply(2.0).toString() + "|" +
  (3.0).divide(2.0).toString() + "|" +
  (5.5).remainder(2.0).toString() + "|" +
  (2.0).exponentiate(3.0).toString() + "|" +
  (-1.5).positive().toString() + "|" +
  (1.5).negate().toString()
)
Console.log(
  ((0.0).equals(-0.0)).toString() + "|" +
  (Float.getNaN().equals(Float.getNaN())).toString() + "|" +
  Float.getNaN().compareTo(1.0).toString() + "|" +
  (1.5).compareTo(2.0).toString() + "|" +
  (1.5).hashCode().equals((1.5).hashCode()).toString()
)
Console.log(
  ("a").add("b") + "|" +
  (("a").equals("a")).toString() + "|" +
  (("a").equals("b")).toString() + "|" +
  ("a").compareTo("b").toString() + "|" +
  ("b").compareTo("a").toString() + "|" +
  ("a").compareTo("a").toString() + "|" +
  ("a").hashCode().equals(("a").hashCode()).toString()
)
Console.log(
  true.not().toString() + "|" +
  true.equals(false).toString() + "|" +
  false.equals(false).toString() + "|" +
  true.hashCode().toString() + "|" +
  false.hashCode().toString()
)
Console.log(String.fromCharCode(65) + "|" + String.fromCodePoint(0x1f600))
Console.log(String.raw(new Template(["a\\n", "b"]), 5))

let root = new Error("root")
let error = new Error("boom", root)
Console.log(error.name + "|" + error.message + "|" + error.toString() + "|" + (error.cause == root).toString() + "|" + (error.stack != undefined).toString())
error.name = "Custom"
error.message = "changed"
error.cause = undefined
Console.log(error.toString() + "|" + (error.cause == undefined).toString())
"#,
        "9|5|14|3|1|8\n3|15|4|8|2|9223372036854775807|7|7|-8\ntrue|false|0|2|1|7\n2|1|3|1.5|1.5|8|-1.5|-1.5\ntrue|false|3|0|true\nab|true|false|0|2|1|true\nfalse|false|true|1|0\nA|😀\na\\n5b\nError|boom|Error: boom|true|true\nCustom: changed|true\n",
    );
}

#[test]
fn traps_on_invalid_core_std_arguments() {
    let javascript = run_tsh("Console.log(String.fromCodePoint(0x110000))\n");
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "invalid code point must trap");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("invalid Unicode code point"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let javascript = run_tsh("Console.log(\"x\".repeat(-1))\n");
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "negative repeat count must trap");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("repeat count must be nonnegative"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let javascript = run_tsh("Console.log((7).toString(1))\n");
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "invalid radix must trap");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("radix must be between 2 and 36"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn runs_generic_rtti_interfaces_and_casts() {
    assert_run(
        r#"
class Box<T> {
  constructor(public value: T) {}
}
interface Named {
  name(): String
}
class Person implements Named {
  name(): String { return "person" }
}
function isType<T>(value: unknown): Boolean {
  return value instanceof T
}
function castTo<T>(value: unknown): T {
  return value as T
}
const numberBox = new Box<Int>(1)
const stringBox = Box<String>("x")
const person = new Person()
const unionValue = 5
Console.log(
  (numberBox instanceof Box<Int>) + "|" + (numberBox instanceof Box<String>) + "|" +
  (stringBox instanceof Box<String>) + "|" + isType<Int>(3) + "|" + isType<String>(3) + "|" +
  (person instanceof Named) + "|" + (unionValue instanceof (Int | String)) + "|" +
  (unionValue instanceof (Int & String)) + "|" + castTo<String>("ok")
)
"#,
        "true|false|true|true|false|true|true|false|ok\n",
    );

    let javascript = run_tsh(
        "function castTo<T>(value: unknown): T { return value as T }\ncastTo<Int>(\"bad\")\n",
    );
    let Some(output) = run_node(&javascript) else {
        return;
    };
    assert!(!output.status.success(), "failed generic cast must trap");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cast to T failed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn runs_stdlib_runtime_surface() {
    assert_run(
        r#"
import { Map, Set } from "std/collections"
import { Math, JSON } from "std/utils"
import { Promise, PromiseSettledResult, setTimeout, AbortController } from "std/async"
import { Uint8Array, DataView, ArrayBuffer } from "std/binary"
import { RegExp } from "std"
import { Ordering } from "std/operator"

const map = new Map<String, Int>()
map.set("a", 1)
map.set("b", 2)
const set = new Set<Int>([1, 2, 2, 3])
let entries = ""
for (const [key, value] of map) { entries += key + value }
let values = ""
for (const value of set) { values += value }
const array = [1, 2, 3]
let points = ""
for (const point of "ab".iterator()) { points += point }
const parsed = await JSON.parse("{\"a\": 2}")
const text = await JSON.stringify([1, 2])
const bytes = new Uint8Array([1, 2, 3])
const view = new DataView(new ArrayBuffer(4))
view.setInt8(0, 7)
const all = await Promise.all([1, Promise.resolve(2), 3])
const settled = await Promise.allSettled([Promise.resolve(4), Promise.reject(new Error("boom"))])
const raced = await Promise.race([Promise.resolve(9)])
const controller = new AbortController()
controller.abort()
let timed = false
await new Promise<void>((resolve) => { setTimeout(() => { timed = true; resolve() }, 1) })
Console.log(
  entries + "|" + values + "|" + array.length + "|" + points + "|" + parsed.a + "|" +
  text + "|" + bytes[1] + "|" + view.getInt8(0) + "|" + all.length + "|" + all[1] + "|" +
  settled[0].value + "|" + settled[1].reason.message + "|" + raced + "|" + controller.signal.aborted + "|" + timed + "|" +
  new RegExp("a+").test("caa") + "|" + Math.floor(2.9) + "|" + Ordering.Less + "|" + (2 < 3)
)
"#,
        "a1b2|123|3|ab|2|[1,2]|2|7|3|2|4|boom|9|true|true|true|2|0|true\n",
    );
}

#[test]
fn runs_hashable_collections_and_core_collection_adapters() {
    assert_run(
        r#"
import { Map, Set, Iterator, IteratorResult, Array } from "std/collections"
import type { Hashable } from "std/types"
import type { Equatable } from "std/operator"

class Key implements Hashable {
  constructor(public id: Int) {}
  equals(other: Key): Boolean { return this.id == other.id }
  hashCode(): Int { return this.id * 31 }
}

class EqKey implements Equatable<EqKey> {
  constructor(public id: Int) {}
  equals(other: EqKey): Boolean { return this.id == other.id }
}

class BaseKey implements Hashable {
  constructor(public id: Int) {}
  equals(other: BaseKey): Boolean { return this.id == other.id }
  hashCode(): Int { return this.id }
}

class ChildKey extends BaseKey {}

const first = new Key(1)
const equal = new Key(1)
const second = new Key(2)
const map = new Map<Key, String>()
map.set(first, "one")
map.set(equal, "uno")
map.set(second, "two")

const identityMap = new Map<EqKey, String>()
const identityFirst = new EqKey(1)
identityMap.set(identityFirst, "first")

const inheritedMap = new Map<BaseKey, String>()
inheritedMap.set(new ChildKey(7), "seven")

const set = new Set<Key>()
set.add(first)
set.add(equal)
set.add(second)
const setCursor = set.entries()
const setEntries = setCursor.toArray()

const primitive = new Map<Float, String>()
primitive.set(Float.getNaN(), "nan")
primitive.set(0.0, "zero")
primitive.set(-0.0, "negative-zero")

const groups = Map.groupBy([1, 2, 3, 4], (value, index) => value % 2)
const inserted = new Map<String, Array<Int>>()
const firstGroup = inserted.getOrInsert("odd", [1])
firstGroup.push(3)
const computed = inserted.getOrInsertComputed("even", () => [2])
computed.push(4)
const hit = inserted.getOrInsertComputed("odd", () => [99])

const values = [1]
const pushed = values.push(2)
const unshifted = values.unshift(0)
const iterator = Iterator.concat([1, 2], Iterator.from([3]))
const iteratorValues = iterator.toArray()

Console.log(
  map.size.toString() + ":" + map.size.equals(2) + ":" + map.has(equal) + ":" + map.get(first) + ":" +
  map.delete(equal) + ":" + map.size.toString()
)
Console.log(
  identityMap.has(identityFirst) + ":" + identityMap.has(new EqKey(1)) + ":" +
  inheritedMap.has(new BaseKey(7))
)
Console.log(
  set.size.toString() + ":" + set.size.equals(2) + ":" + set.has(new Key(1)) + ":" +
    setEntries[0][0].id + setEntries[0][1].id + ":" + (setEntries[0] instanceof Array) +
    ":" + (setCursor instanceof Iterator)
)
Console.log(
  primitive.size.toString() + ":" + primitive.has(Float.getNaN()) + ":" +
  primitive.get(0.0) + ":" + primitive.has(-0.0)
)
Console.log(
  groups.get(1).join(",") + ":" + groups.get(0).join(",") + ":" +
  inserted.get("odd").join(",") + ":" + inserted.get("even").join(",") + ":" +
  hit.join(",")
)
Console.log(
  pushed.toString() + ":" + pushed.equals(2) + ":" +
  unshifted.toString() + ":" + unshifted.equals(3) + ":" +
  iteratorValues.join(",") + ":" + (iterator instanceof Iterator)
)
"#,
        "2:true:true:uno:true:1\ntrue:false:true\n2:true:true:11:true:true\n2:true:negative-zero:true\n1,3:2,4:1,3:2,4:1,3\n2:true:3:true:1,2,3:true\n",
    );
}

#[test]
fn runs_promise_try_and_preserves_ordinary_thenables() {
    assert_run(
        r#"
import { Promise } from "std/async"
import { Error } from "std"

class Thenable {
  then(resolve): void { resolve(99) }
}
const thenable = new Thenable()

async function main(): Promise<void> {
  const tried = await Promise.try((left: Int, right: Int) => left + right, 2, 3)
  const ordinary = await Promise.resolve(thenable)
  const thenResult = await Promise.resolve(thenable).then((value) => value instanceof Thenable)
  const catchResult = await Promise.reject(new Error("rejected")).catch(() => thenable)
  const finallyResult = await Promise.resolve(7).finally(() => thenable)
  const genuine = Promise.resolve(8)
  const adopted = Promise.resolve(genuine)
  const rejected = await Promise.try(() => "x".normalize("BAD"))
    .catch((error: Error) => error.name)

  Console.log("" + tried)
  Console.log(ordinary instanceof Thenable)
  Console.log(thenResult)
  Console.log(catchResult instanceof Thenable)
  Console.log("" + finallyResult)
  Console.log(adopted === genuine)
  Console.log(rejected)
}

await main()
"#,
        "5\ntrue\ntrue\ntrue\n7\ntrue\nRangeError\n",
    );
}

#[test]
fn runs_array_from_async_and_iterator_release_paths() {
    assert_run(
        r#"
import { Array, IteratorResult } from "std/collections"
import { Promise } from "std/async"
import type { Disposable } from "std/types"

class FailingElement implements Iterable<Promise<Int>, void, IteratorResult<Promise<Int>, void>>, Disposable {
  done: Boolean = false
  iterator(): FailingElement { return this }
  next(): IteratorResult<Promise<Int>, void> {
    if (this.done) return IteratorResult.Done(undefined)
    this.done = true
    return IteratorResult.Yield(Promise.reject(new Error("element")))
  }
  dispose(): void { this.done = true }
}

class FailingRelease implements Iterable<Int>, Disposable<Promise<void, Error>> {
  current: Int = 0
  iterator(): FailingRelease { return this }
  next(): IteratorResult<Int, void> {
    this.current += 1
    return IteratorResult.Yield(this.current)
  }
  dispose(): Promise<void, Error> {
    return Promise.reject(new Error("release"))
  }
}

async function main(): Promise<void> {
  const values = await Array.fromAsync([Promise.resolve(1), 2], (value, index) => {
    return Promise.resolve(value + index)
  })
  const codePoints = await Array.fromAsync("a💡")
  let mapperError = ""
  let elementError = ""
  let releaseError = ""
  try {
    await Array.fromAsync([1], () => Promise.reject(new Error("mapper")))
  } catch (error: Error) {
    mapperError = error.message
  }
  try {
    await Array.fromAsync(new FailingElement())
  } catch (error: Error) {
    elementError = error.message
  }
  try {
    await Array.fromAsync(new FailingRelease(), () => Promise.reject(new Error("mapper")))
  } catch (error: Error) {
    releaseError = error.message
  }
  Console.log(values.join(",") + ":" + codePoints.join(",") + ":" + mapperError + ":" + elementError + ":" + releaseError)
}

await main()
"#,
        "1,3:a,💡:mapper:element:release\n",
    );
}

#[test]
fn runs_abort_dispose_and_string_unicode_adapters() {
    assert_run(
        r#"
import { AbortController } from "std/async"

const controller = new AbortController()
controller.dispose()
const composed = "e\u0301".normalize("NFC")
const malformed = String.fromCharCode(0xD800)
Console.log(
  controller.signal.aborted + ":" + composed + ":" +
  malformed.isWellFormed() + ":" + malformed.toWellFormed()
)
"#,
        "true:é:false:�\n",
    );
}

#[test]
fn writes_typed_array_elements_through_index_assignment() {
    assert_run(
        r#"
import { Console } from "std/process"
import { Uint8Array, Int32Array, Float64Array } from "std/binary"

const bytes = new Uint8Array(2)
bytes[0] = 258
bytes[1] = 4

const ints = new Int32Array(1)
ints[0] = -7

const floats = new Float64Array(1)
floats[0] = 1.5

Console.log(bytes[0], bytes[1], ints[0], floats[0])
"#,
        "2 4 -7 1.5\n",
    );
}

fn assert_project_stdout(files: &[(&str, &str)], entry: &str, expected: &str) {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "tsp-backend-js-project-{}-{unique}",
        std::process::id()
    ));
    for (name, source) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create fixture directory");
        }
        std::fs::write(path, source).expect("write fixture");
    }
    let javascript = emit_project(&dir, entry).unwrap_or_else(|diagnostics| {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("project emission failed: {diagnostics:#?}");
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert_node_stdout(&javascript, expected);
}

#[test]
fn runs_project_with_parent_relative_imports() {
    assert_project_stdout(
        &[
            (
                "shared/lib.tsp",
                "export const base: Int = 7\nexport function twice(n: Int): Int { return n * 2 }\n",
            ),
            (
                "app/entry.tsp",
                "import { Console } from \"std/process\"\nimport { base, twice } from \"../shared/lib\"\nConsole.log(twice(base))\n",
            ),
        ],
        "app/entry.tsp",
        "14\n",
    );
}

#[test]
fn runs_merged_namespaces_referencing_earlier_exported_members() {
    assert_run(
        r#"
namespace Counter {
  export let value = 0
}
namespace Counter {
  export function reset() {
    value = 0
  }
  export function bump(step: Int): Int {
    value += step
    return value
  }
}
Counter.value = 10
Console.log(Counter.bump(7))
Counter.reset()
Console.log(Counter.value)
"#,
        "17\n0\n",
    );
}

#[test]
fn runs_live_mutable_reexports() {
    assert_project_stdout(
        &[
            (
                "a.tsp",
                "export let counter = 10\nexport function bump(delta: Int): Int { counter += delta; return counter }\n",
            ),
            (
                "barrel.tsp",
                "export { counter, bump } from \"./a\"\n",
            ),
            (
                "star.tsp",
                "export * from \"./a\"\n",
            ),
            (
                "main.tsp",
                "import { Console } from \"std/process\"\nimport { counter, bump } from \"./barrel\"\nimport { counter as wildcardCounter, bump as wildcardBump } from \"./star\"\nConsole.log(counter)\nbump(7)\nConsole.log(counter)\nConsole.log(wildcardCounter)\nwildcardBump(3)\nConsole.log(wildcardCounter)\n",
            ),
        ],
        "main.tsp",
        "10\n17\n17\n20\n",
    );
}

#[test]
fn runs_console_log_with_zero_and_multiple_arguments() {
    assert_run(
        r#"
Console.log()
Console.log("a")
Console.log("a", 2, true)
Console.log("x", undefined, null)
"#,
        "\na\na 2 true\nx undefined null\n",
    );
}

#[test]
fn runs_anonymous_generator_function_expression() {
    assert_run(
        r#"
const values = function* (): Generator<Int> {
  yield 1
  yield 2
}
let text = ""
for (const value of values()) {
  text += value
}
Console.log(text)
"#,
        "12\n",
    );
}

#[test]
fn preserves_custom_length_properties_while_wrapping_builtin_lengths() {
    assert_run(
        r#"
import { Uint8Array } from "std/binary"

class Box {
  length: Int = 7
}
const box = new Box()
const text = "abc"
const array = [1, 2, 3]
const bytes = new Uint8Array(2)
Console.log(
  (box.length === 7).toString() + "|" +
  (text.length.toString() === "3").toString() + "|" +
  (array.length.toString() === "3").toString() + "|" +
  (bytes.length.toString() === "2").toString()
)
"#,
        "true|true|true|true\n",
    );
}
