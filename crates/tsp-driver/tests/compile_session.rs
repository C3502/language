use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use tsp_backend_c::NativeOptions;
use tsp_driver::{
    build_native_model, compile_c_with_interrupt, compile_js_model, emit_declaration_graph,
    emit_prepared_declaration_graph, CompileError, CompileSession,
};
use tsp_sema::{MemoryFs, SemanticModel};

#[test]
fn compile_session_caches_preparation_and_honors_interrupts() {
    let model = SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let mut session = CompileSession::new(&model);
    let first = session
        .prepare_for_codegen()
        .expect("first preparation should succeed") as *const _;
    let second = session
        .prepare_for_codegen()
        .expect("second preparation should use the cache") as *const _;
    assert_eq!(first, second);
    let compiled = session.compile().expect("lowering should succeed");
    assert!(!compiled.has_errors());

    let interrupt = Arc::new(AtomicBool::new(true));
    let mut interrupted = CompileSession::with_interrupt(&model, Some(&interrupt));
    assert!(matches!(
        interrupted.prepare_for_codegen(),
        Err(CompileError::Interrupted)
    ));
    assert!(interrupt.load(Ordering::SeqCst));
}

#[test]
fn compile_js_rejects_semantic_errors_and_returns_diagnostics() {
    let model = SemanticModel::analyze_file(
        "semantic-error.tsp",
        r#"const value: Int = "not an integer";"#,
    );
    assert!(model.has_errors());

    let output = compile_js_model(&model);

    assert!(output.code.is_empty());
    assert!(output.diagnostics.has_errors());
    assert!(!output.diagnostics.is_empty());
}

#[test]
fn borrowed_interrupt_is_observed_after_session_creation() {
    let model = SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let interrupt = AtomicBool::new(false);
    let mut session = CompileSession::with_atomic_interrupt(&model, Some(&interrupt));

    interrupt.store(true, Ordering::SeqCst);

    assert!(matches!(
        session.prepare_for_codegen(),
        Err(CompileError::Interrupted)
    ));
}

#[test]
fn compile_c_with_interrupt_rejects_an_already_set_flag() {
    let model = SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let interrupt = AtomicBool::new(true);

    assert!(matches!(
        compile_c_with_interrupt(&model, Some(&interrupt)),
        Err(CompileError::Interrupted)
    ));
}

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

fn temp_program_path(stem: &str, extension: &str) -> PathBuf {
    let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "tsp-driver-contract-{}-{id}-{stem}{extension}",
        std::process::id()
    ))
}

fn analyze_project(files: &[(&str, &str)], entry: &str) -> SemanticModel {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    let model = SemanticModel::analyze_project(entry, &fs);
    assert!(
        !model.has_errors(),
        "unexpected semantic errors: {:#?}",
        model.diagnostics()
    );
    model
}

fn run_js(model: &SemanticModel) -> Vec<String> {
    let output = compile_js_model(model);
    assert!(
        !output.diagnostics.has_errors(),
        "unexpected JS backend errors: {:#?}",
        output.diagnostics
    );
    let path = temp_program_path("program", ".mjs");
    fs::write(&path, &output.code).expect("write generated JavaScript module");
    let result = Command::new("node")
        .arg(&path)
        .output()
        .expect("execute node; is Node.js installed?");
    let _ = fs::remove_file(&path);
    assert!(
        result.status.success(),
        "node exited with {}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

fn run_native(model: &SemanticModel) -> Vec<String> {
    let path = temp_program_path("program", std::env::consts::EXE_SUFFIX);
    build_native_model(
        model,
        &path,
        &NativeOptions {
            opt_level: 0,
            sanitize: true,
            interrupt: None,
        },
    )
    .unwrap_or_else(|error| panic!("native build failed: {error}"));
    let result = Command::new(&path)
        .output()
        .expect("execute compiled native binary");
    let _ = fs::remove_file(&path);
    assert!(
        result.status.success(),
        "native binary exited with {}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Compiles `files` for both the JS and native backends, runs each artifact,
/// and asserts the exact stdout lines they print.
fn assert_js_and_native_output(files: &[(&str, &str)], entry: &str, expected: &[&str]) {
    let model = analyze_project(files, entry);
    let expected: Vec<String> = expected.iter().map(|line| (*line).to_owned()).collect();
    assert_eq!(run_js(&model), expected, "JavaScript backend stdout");
    assert_eq!(run_native(&model), expected, "native backend stdout");
}

const IMPLEMENTATION_EXPLICIT_FILES: &[(&str, &str)] = &[
    (
        "/app/api.d.tsp",
        r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function add(a: Int, b: Int): Int
@Implementation("./impl.tsp")
export function add(a: String, b: String): String

@Implementation("./impl.tsp")
export class Box {
  public value: Int
  constructor(value: Int)
  doubled(): Int
  static create(value: Int): Box
}

@Implementation("./impl.tsp")
export const BASE: Int

@Implementation("./impl.tsp")
export namespace Tools {
  export const BASE: Int
  export function double(value: Int): Int
}

@Implementation("./impl.tsp")
export default function scale(value: Int): Int
"#,
    ),
    (
        "/app/impl.tsp",
        r#"
export function add(a: Int, b: Int): Int { return a + b }
export function add(a: String, b: String): String { return a + b }
export class Box {
  public value: Int
  constructor(value: Int) { this.value = value }
  doubled(): Int { return this.value * 2 }
  static create(value: Int): Box { return new Box(value) }
}
export const BASE: Int = 9
export namespace Tools {
  export const BASE: Int = 3
  export function double(value: Int): Int { return value * 2 }
}
export default function scale(value: Int): Int { return value * 3 }
"#,
    ),
    (
        "/app/main.tsp",
        r#"
import { add, Box, BASE, Tools } from "./api.d.tsp"
import scale from "./api.d.tsp"
import { Console } from "std/process"

const box = Box.create(BASE)
Console.info(add(2, 3).toString())
Console.info(add("a", "b"))
Console.info(box.doubled().toString())
Console.info(scale(4).toString())
Console.info(Tools.BASE.toString())
Console.info(Tools.double(Tools.BASE).toString())
"#,
    ),
];

#[test]
fn explicit_implementation_links_compile_and_run_on_js_and_native() {
    assert_js_and_native_output(
        IMPLEMENTATION_EXPLICIT_FILES,
        "/app/main.tsp",
        &["5", "ab", "18", "12", "3", "6"],
    );
}

#[test]
fn same_stem_declaration_files_link_without_annotations() {
    assert_js_and_native_output(
        &[
            (
                "/app/foo.d.tsp",
                r#"
export function twice(value: Int): Int
export const GREETING: String
export class Box {
  constructor(value: Int)
  get(): Int
}
"#,
            ),
            (
                "/app/foo.tsp",
                r#"
export function twice(value: Int): Int { return value * 2 }
export const GREETING: String = "hello"
export class Box {
  private value: Int
  constructor(value: Int) { this.value = value }
  get(): Int { return this.value }
}
"#,
            ),
            (
                "/app/main.tsp",
                r#"
import { twice, GREETING, Box } from "./foo.d.tsp"
import { Console } from "std/process"

Console.info(twice(new Box(4).get()).toString())
Console.info(GREETING)
"#,
            ),
        ],
        "/app/main.tsp",
        &["8", "hello"],
    );
}

#[test]
fn workspace_exports_types_and_source_contract_links_implementations() {
    assert_js_and_native_output(
        &[
            (
                "/ws/tsp.json",
                r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
            ),
            (
                "/ws/packages/lib/tsp.json",
                r#"{
  "name": "@acme/lib",
  "version": "1.0.0",
  "exports": { ".": { "types": "./dist/index.d.tsp", "source": "./src/index.tsp" } }
}"#,
            ),
            (
                "/ws/packages/lib/dist/index.d.tsp",
                r#"
export function add(a: Int, b: Int): Int
export function add(a: String, b: String): String
export class Box {
  constructor(value: Int)
  value: Int
  doubled(): Int
}
export const BASE: Int
"#,
            ),
            (
                "/ws/packages/lib/src/index.tsp",
                r#"
export function add(a: Int, b: Int): Int { return a + b }
export function add(a: String, b: String): String { return a + b }
export class Box {
  public value: Int
  constructor(value: Int) { this.value = value }
  doubled(): Int { return this.value * 2 }
}
export const BASE: Int = 9
"#,
            ),
            (
                "/ws/packages/app/tsp.json",
                r#"{
  "name": "@acme/app",
  "version": "0.1.0",
  "dependencies": { "@acme/lib": "^1.0.0" }
}"#,
            ),
            (
                "/ws/packages/app/src/main.tsp",
                r#"
import { add, Box, BASE } from "@acme/lib"
import { Console } from "std/process"
const box = new Box(BASE)
Console.info(add(2, 3).toString())
Console.info(add("x", "y"))
Console.info(box.doubled().toString())
"#,
            ),
        ],
        "/ws/packages/app/src/main.tsp",
        &["5", "xy", "18"],
    );
}

#[test]
fn declaration_file_enums_interfaces_and_inheritance_link_implementations() {
    assert_js_and_native_output(
        &[
            (
                "/app/api.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export enum Color {
  Red = 1,
  Green = 2
}

export interface Greeter {
  default greet(name: String): String
}

@Implementation("./impl.tsp")
export class Friendly implements Greeter {
  greet(name: String): String
}

@Implementation("./impl.tsp")
export class Loud implements Greeter {
}

@Implementation("./impl.tsp")
export class Base {
  constructor(value: Int)
  protected value: Int
  read(): Int
}

@Implementation("./impl.tsp")
export class Child extends Base {
  constructor(value: Int)
  twice(): Int
}
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export enum Color {
  Red = 1,
  Green = 2
}
export interface Greeter {
  greet(name: String): String { return "default " + name }
}
export class Friendly implements Greeter {
  greet(name: String): String { return "hi " + name }
}
export class Loud implements Greeter {
}
export class Base {
  protected value: Int
  constructor(value: Int) { this.value = value }
  read(): Int { return this.value }
}
export class Child extends Base {
  constructor(value: Int) { super(value) }
  twice(): Int { return this.read() * 2 }
}
"#,
            ),
            (
                "/app/main.tsp",
                r#"
import { Base, Child, Color, Friendly, Greeter, Loud } from "./api.d.tsp"
import { Console } from "std/process"

function code(color: Color): Int {
  return match (color) {
    Color.Red => 1,
    Color.Green => 2
  }
}

Console.info(new Friendly().greet("bob"))
const greeter: Greeter = new Loud()
Console.info(greeter.greet("sam"))
Console.info(code(Color.Green).toString())
const child: Base = new Child(6)
Console.info(child.read().toString())
Console.info((child as Child).twice().toString())
"#,
            ),
        ],
        "/app/main.tsp",
        &["hi bob", "default sam", "2", "6", "12"],
    );
}

#[test]
fn declaration_file_macro_implementation_link_expands_and_runs() {
    assert_js_and_native_output(
        &[
            (
                "/app/api.d.tsp",
                r#"
import { Implementation } from "std"
import type { FunctionDeclaration, Node } from "std/ast"

@Implementation("./impl.tsp")
export macro constant(fn: FunctionDeclaration, value: Int): Node
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
import type { FunctionDeclaration, Node } from "std/ast"

export macro constant(fn: FunctionDeclaration, value: Int): Node {
  const name = fn.getIdentifier()?.getName() ?? ""
  return quote {
    function ${name}(): Int { return ${value} }
  }
}
"#,
            ),
            (
                "/app/main.tsp",
                r#"
import { constant } from "./api.d.tsp"
import { Console } from "std/process"

@constant(42)
function generated(): Int { return 0 }

Console.info(generated().toString())
"#,
            ),
        ],
        "/app/main.tsp",
        &["42"],
    );
}

#[test]
fn prepared_declarations_preserve_non_macro_output_exactly() {
    let model = SemanticModel::analyze_file(
        "/app/src/public.tsp",
        r#"
/**
 * Adds two values.
 * @param left left operand
 * @param right right operand
 * @returns the sum
 */
export function add(left: Int, right: Int): Int {
  return left + right
}

/**
 * A public box.
 */
export class Box {
  public value: Int
  constructor(value: Int) { this.value = value }
  public read(): Int { return this.value }
}
"#,
    );
    assert!(!model.has_errors(), "{:#?}", model.diagnostics());
    let output_path = Path::new("/app/dist/public.d.tsp");
    let baseline = emit_declaration_graph(&model, model.modules().entry, output_path)
        .expect("baseline declaration graph");

    let mut session = CompileSession::new(&model);
    let prepared = session
        .prepare_for_codegen()
        .expect("interrupt-free preparation");
    assert!(!prepared.had_user_macros());
    let emitted =
        emit_prepared_declaration_graph(prepared, output_path).expect("prepared declaration graph");

    assert_eq!(emitted, baseline);
    let declaration = &emitted[0].content;
    assert!(
        declaration.contains(
            "/**\n * Adds two values.\n * @param left left operand\n * @param right right operand\n * @returns the sum\n */\n@Implementation(\"../src/public.tsp\")\nexport function add(left: Int, right: Int): Int;"
        ),
        "{declaration}"
    );
    assert!(
        declaration.contains(
            "/**\n * A public box.\n */\n@Implementation(\"../src/public.tsp\")\nexport class Box"
        ),
        "{declaration}"
    );
    assert!(declaration.contains("public read(): Int;"), "{declaration}");
}

#[test]
fn prepared_declarations_include_macro_generated_exports_and_macro_signatures() {
    let model = SemanticModel::analyze_file(
        "/app/src/public.tsp",
        r#"
import { ClassDeclaration, Node } from "std/ast"

/**
 * Exposes a generated public class.
 * @param offset value added by the generated method
 */
export macro expose(declaration: ClassDeclaration, offset: Int): Node {
  return quote {
    export class Box {
      public value: Int
      constructor(value: Int) { this.value = value }
      public generated(): Int { return this.value + ${offset} }
    }
  }
}

/**
 * Original class documentation remains attached to the expanded export.
 */
@expose(7)
export class Box {
  placeholder(): Int { return 0 }
}
"#,
    );
    assert!(!model.has_errors(), "{:#?}", model.diagnostics());

    let mut session = CompileSession::new(&model);
    let prepared = session
        .prepare_for_codegen()
        .expect("interrupt-free preparation");
    assert!(prepared.had_user_macros());
    assert!(
        !prepared.has_errors(),
        "{:#?}",
        prepared.model_diagnostics()
    );

    let entry = prepared.model().modules().entry;
    assert_eq!(
        prepared.model().modules().module(entry).path,
        "/app/src/public.tsp"
    );
    let emitted = emit_prepared_declaration_graph(prepared, Path::new("/app/dist/public.d.tsp"))
        .expect("prepared declaration graph");
    assert_eq!(emitted.len(), 1);
    let declaration = &emitted[0].content;

    assert!(
        declaration.contains(
            "/**\n * Exposes a generated public class.\n * @param offset value added by the generated method\n */\n@Implementation(\"../src/public.tsp\")\nexport macro expose(declaration: ClassDeclaration, offset: Int): Node;"
        ),
        "{declaration}"
    );
    assert!(
        declaration.contains(
            "/**\n * Original class documentation remains attached to the expanded export.\n */\n@Implementation(\"../src/public.tsp\")\nexport class Box"
        ),
        "{declaration}"
    );
    assert!(
        declaration.contains("public generated(): Int;"),
        "{declaration}"
    );
    assert!(!declaration.contains("placeholder"), "{declaration}");

    let parsed = tsp_syntax::parse_declaration(tsp_diagnostics::SourceId(0), declaration);
    assert!(
        !parsed.diagnostics.has_errors(),
        "generated declaration did not parse: {:#?}\n{declaration}",
        parsed.diagnostics
    );
}
