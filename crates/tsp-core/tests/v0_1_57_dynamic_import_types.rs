use tsp::project::ProjectSource;
use tsp::{check_project_sources, ProjectCheckDiagnostic};

fn check(files: &[(&str, &str)]) -> Vec<ProjectCheckDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_project_sources(&sources)
}

fn messages(diagnostics: &[ProjectCheckDiagnostic]) -> Vec<(String, String)> {
    diagnostics
        .iter()
        .map(|diagnostic| {
            (
                diagnostic
                    .diagnostic
                    .code
                    .clone()
                    .unwrap_or_else(|| diagnostic.phase.fallback_code().to_owned()),
                diagnostic.diagnostic.message.clone(),
            )
        })
        .collect()
}

fn assert_code_message(diagnostics: &[ProjectCheckDiagnostic], code: &str, message: &str) {
    let found = messages(diagnostics);
    assert!(
        found.iter().any(
            |(found_code, found_message)| found_code == code && found_message.contains(message)
        ),
        "expected [{code}] containing {message:?}, got {found:#?}"
    );
}

#[test]
fn typeof_import_members_are_typed_and_missing_members_are_diagnosed() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
export interface Box {
  value: Number
}
export type Alias = String
"#,
        ),
        (
            "src/main.tsp",
            r#"
type Module = typeof import("./lib")

const count: Module.count = 1
const wrong: Module.count = "wrong"
type Box = Module.Box
type Alias = Module.Alias
type Missing = Module.Missing
"#,
        ),
    ]);

    assert_code_message(&diagnostics, "initializer-type-mismatch", "wrong");
    assert_code_message(&diagnostics, "unknown-type", "Missing");
}

#[test]
fn await_dynamic_import_exposes_namespace_value_members() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
export function label(value: Number): String {
  return "ok"
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
const module = await import("./lib")
const count: Number = module.count
const wrong: String = module.count
const label: String = module.label(1)
const wrongReturn: Number = module.label(1)
const missing = module.Missing
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        2,
        "both namespace member reads must be type-checked: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `String`")
                && message.contains("received `Number`")),
        "the exported variable must retain its Number type: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `Number`")
                && message.contains("received `String`")),
        "the exported function must retain its String return type: {found:#?}"
    );
    assert_code_message(&diagnostics, "namespace-member-missing", "Missing");
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "awaiting a dynamic import must not degrade its namespace to unknown: {found:#?}"
    );
}

#[test]
fn dynamic_import_value_is_a_typed_promise_with_module_load_error() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
export const count: Number = 1
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { ModuleLoadError } from "std"
import { Promise } from "std/async"

const loading = import("./lib")
const typed: Promise<typeof import("./lib"), ModuleLoadError> = loading
const fulfilled: typeof import("./lib") = await loading
const count: Number = fulfilled.count
const notNumber: Number = loading
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        1,
        "only the Promise-to-Number assignment must fail: {found:#?}"
    );
    let message = &mismatches[0].1;
    assert!(
        message.contains("Promise<module(") && message.contains("ModuleLoadError"),
        "dynamic import values must be typed as Promise<namespace, ModuleLoadError>: {found:#?}"
    );
    assert!(
        !message.to_lowercase().contains("unknown"),
        "dynamic import values must not be inferred as unknown: {found:#?}"
    );
}

#[test]
fn dynamic_import_infers_namespace_and_rejections_for_static_paths() {
    let diagnostics = check(&[
        (
            "src/init.tsp",
            r#"
import { Error } from "std"
import type { Promise } from "std/async"

export class InitError extends Error {}
declare function initialize(): Promise<void, InitError>
await initialize()
"#,
        ),
        (
            "src/dep.tsp",
            "import \"./init\"\nexport const count: Number = 1",
        ),
        ("src/other.tsp", "export const count: String = \"other\""),
        (
            "src/forward.tsp",
            "const path = \"./dep\"\nawait import(path)",
        ),
        (
            "src/main.tsp",
            r#"
import { ModuleLoadError } from "std"
import type { AwaitedError } from "std/async"
import { InitError } from "./init"

const literal = import("./dep")
const path: String = "./dep"
const fromConst = import(path)
const constPromise: typeof literal = fromConst
const literalForConst: typeof fromConst = literal
const constCount: Number = (await fromConst).count
const constError: AwaitedError<typeof fromConst> = new InitError()
const constLoadError: AwaitedError<typeof fromConst> = new ModuleLoadError()

const stem = "dep"
const templateStem = stem
{
  const stem = "other"
  const fromTemplate = import(`./${templateStem}`)
  const templatePromise: typeof literal = fromTemplate
  const literalForTemplate: typeof fromTemplate = literal
  const templateCount: Number = (await fromTemplate).count
  const templateError: AwaitedError<typeof fromTemplate> = new InitError()
  const templateLoadError: AwaitedError<typeof fromTemplate> = new ModuleLoadError()
}

const forwarded = import("./forward")
const forwardedError: AwaitedError<typeof forwarded> = new InitError()
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{:#?}", messages(&diagnostics));
}

#[test]
fn dynamic_import_paths_distinguish_expanded_calls_with_the_same_span() {
    let diagnostics = check(&[
        ("src/aa.tsp", "export const marker: Number = 1"),
        ("src/bb.tsp", "export const marker: Number = 2"),
        (
            "src/main.tsp",
            r#"
import { ModuleLoadError } from "std"
import type { Promise } from "std/async"
import type { FunctionDeclaration } from "std/ast"
import { parseAst } from "std/ast"

macro Load(target: FunctionDeclaration, path: String, name: String): FunctionDeclaration {
  return parseAst(
    "function " + name + "(): Promise<typeof import(\"" + path + "\"), ModuleLoadError> { const path = \"" + path + "\"; return import(path) }",
    "FunctionDeclaration"
  )
}

@Load("./aa", "loadA")
function loadA() {}

@Load("./bb", "loadB")
function loadB() {}
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{:#?}", messages(&diagnostics));
}

#[test]
fn dynamic_import_error_union_includes_target_and_static_dependency_initialization_errors() {
    let diagnostics = check(&[
        (
            "src/network.tsp",
            r#"
import { Error } from "std"
import { Promise } from "std/async"

export class NetworkError extends Error {}

async function initialize(): Promise<Number, NetworkError> {
  return Promise.reject(new NetworkError())
}

await initialize()
"#,
        ),
        (
            "src/lib.tsp",
            r#"
import "./network"
import { Error } from "std"
import { Promise } from "std/async"

export class DatabaseError extends Error {}

async function initialize(): Promise<Number, DatabaseError> {
  return Promise.reject(new DatabaseError())
}

await initialize()
await initialize()
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { Error, ModuleLoadError } from "std"
import type { AwaitedError } from "std/async"
import { NetworkError } from "./network"
import { DatabaseError } from "./lib"

class UnexpectedError extends Error {}

const loading = import("./lib")
const network: AwaitedError<typeof loading> = new NetworkError()
const database: AwaitedError<typeof loading> = new DatabaseError()
const moduleLoad: AwaitedError<typeof loading> = new ModuleLoadError()
const unexpected: AwaitedError<typeof loading> = new UnexpectedError()
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        1,
        "only the exception that cannot occur during initialization must fail: {found:#?}"
    );
    assert!(
        mismatches[0].1.contains("UnexpectedError"),
        "the mismatch must identify the unlisted exception: {found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "dynamic import rejection types must not degrade to unknown: {found:#?}"
    );
}

#[test]
fn dynamic_import_errors_exclude_macro_only_dependencies() {
    let main = r#"
import { MacroModuleError } from "./macros"
import type { AwaitedError } from "std/async"

const macroOnly = import("./macro-only")
const mixed = import("./mixed")
const cannotReject: AwaitedError<typeof macroOnly> = new MacroModuleError()
const canReject: AwaitedError<typeof mixed> = new MacroModuleError()
"#;
    let diagnostics = check(&[
        (
            "src/macros.tsp",
            r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { ClassDeclaration } from "std/ast"

export class MacroModuleError extends Error {}
export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }

async function initialize(): Promise<Number, MacroModuleError> {
  return Promise.reject(new MacroModuleError())
}

await initialize()
"#,
        ),
        (
            "src/barrel.tsp",
            r#"export { Keep as Decorate } from "./macros""#,
        ),
        (
            "src/macro-only.tsp",
            r#"
import { Decorate } from "./barrel"
@Decorate
class Model {}
"#,
        ),
        (
            "src/mixed.tsp",
            r#"
import { Keep, MacroModuleError } from "./macros"
@Keep
class Model {}
"#,
        ),
        ("src/main.tsp", main),
    ]);

    let [diagnostic] = diagnostics.as_slice() else {
        panic!("{:#?}", messages(&diagnostics));
    };
    assert_eq!(
        diagnostic.diagnostic.code.as_deref(),
        Some("initializer-type-mismatch")
    );
    let span = diagnostic.diagnostic.span;
    let line_start = main.find("const cannotReject").unwrap();
    let line_end = main.find("const canReject").unwrap();
    assert!(
        (line_start..line_end).contains(&span.start),
        "{diagnostic:?}"
    );
}

#[test]
fn dynamic_import_initialization_errors_handle_cycles_and_duplicate_dependencies() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import "./b"
import "./b"
import { Error } from "std"
import { Promise } from "std/async"

export class AError extends Error {}

async function initialize(): Promise<Number, AError> {
  return Promise.reject(new AError())
}

await initialize()
"#,
        ),
        (
            "src/b.tsp",
            r#"
import "./a"
import { Error } from "std"
import { Promise } from "std/async"

export class BError extends Error {}

async function initialize(): Promise<Number, BError> {
  return Promise.reject(new BError())
}

await initialize()
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { ModuleLoadError } from "std"
import type { AwaitedError } from "std/async"
import { AError } from "./a"
import { BError } from "./b"

const loading = import("./a")
const a: AwaitedError<typeof loading> = new AError()
const b: AwaitedError<typeof loading> = new BError()
const moduleLoad: AwaitedError<typeof loading> = new ModuleLoadError()
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    assert!(
        !found
            .iter()
            .any(|(code, _)| code == "initializer-type-mismatch"),
        "cyclic and duplicated dependencies must contribute each exception once: {found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "cyclic dynamic import rejection types must not degrade to unknown: {found:#?}"
    );
}

#[test]
fn dynamic_import_initialization_errors_include_each_top_level_await() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
import { Error } from "std"
import { Promise } from "std/async"

export class FirstError extends Error {}
export class SecondError extends Error {}

async function first(): Promise<Number, FirstError> {
  return Promise.reject(new FirstError())
}

async function second(): Promise<Number, SecondError> {
  return Promise.reject(new SecondError())
}

await first()
await second()
"#,
        ),
        (
            "src/main.tsp",
            r#"
import type { AwaitedError } from "std/async"
import { FirstError, SecondError } from "./lib"

const loading = import("./lib")
const first: AwaitedError<typeof loading> = new FirstError()
const second: AwaitedError<typeof loading> = new SecondError()
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    assert!(
        !found
            .iter()
            .any(|(code, _)| code == "initializer-type-mismatch"),
        "every unhandled top-level await exception must enter the union: {found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "multiple top-level await exceptions must not degrade to unknown: {found:#?}"
    );
}

#[test]
fn dynamic_import_excludes_handled_top_level_rejections() {
    let diagnostics = check(&[
        (
            "src/lib.tsp",
            r#"
import { Error } from "std"
import { Promise } from "std/async"

export class HandledError extends Error {}

async function initialize(): Promise<Number, HandledError> {
  return Promise.reject(new HandledError())
}

try {
  await initialize()
} catch (error) {
  const handled: HandledError = error
}
"#,
        ),
        (
            "src/main.tsp",
            r#"
import type { AwaitedError } from "std/async"
import { HandledError } from "./lib"

const loading = import("./lib")
const handled: AwaitedError<typeof loading> = new HandledError()
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        1,
        "a caught top-level rejection must not enter the dynamic import error type: {found:#?}"
    );
    assert!(
        mismatches[0].1.contains("HandledError"),
        "the handled exception must remain outside the rejection union: {found:#?}"
    );
}

#[test]
fn dynamic_import_excludes_caught_members_of_an_awaited_rejection_union() {
    let diagnostics = check(&[
        (
            "src/init.tsp",
            r#"
import { Error, Union } from "std"
import type { Promise } from "std/async"

export class HandledError extends Error {}
export class UnhandledError extends Error {}
export class CleanupError extends Error {}

declare function initialize(): Promise<void, Union<HandledError, UnhandledError>>
declare function cleanup(): Promise<void, CleanupError>

try {
  await initialize()
} catch (error: HandledError) {
} finally {
  await cleanup()
}
"#,
        ),
        ("src/lib.tsp", r#"import "./init""#),
        (
            "src/main.tsp",
            r#"
import { ModuleLoadError } from "std"
import type { AwaitedError } from "std/async"
import type { CleanupError, HandledError, UnhandledError } from "./init"

declare const handled: HandledError
declare const unhandled: UnhandledError
declare const cleanup: CleanupError

const loading = import("./lib")
const propagated: AwaitedError<typeof loading> = unhandled
const release: AwaitedError<typeof loading> = cleanup
const load: AwaitedError<typeof loading> = new ModuleLoadError()
const caught: AwaitedError<typeof loading> = handled
"#,
        ),
    ]);

    assert_eq!(
        diagnostics.len(),
        1,
        "expected only the caught member to be rejected: {diagnostics:#?}"
    );
    assert_code_message(&diagnostics, "initializer-type-mismatch", "::HandledError`");
}

#[test]
fn type_query_imports_do_not_cross_match_same_named_modules() {
    let diagnostics = check(&[
        ("src/a/lib.tsp", "export const value: Number = 1"),
        ("src/b/lib.tsp", r#"export const value: String = "b""#),
        (
            "src/main.tsp",
            r#"
import * as AValue from "./a/lib"
import * as BValue from "./b/lib"

type A = typeof import("./a/lib")
type B = typeof import("./b/lib")

const a: A.value = 1
const b: B.value = "b"
const wrongA: A.value = "a"
const wrongB: B.value = 1
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        2,
        "each same-named module must contribute exactly one mismatch: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `Number`")
                && message.contains("received `\"a\"`")),
        "A.value must resolve to src/a/lib.tsp: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `String`")
                && message.contains("received `1.0`")),
        "B.value must resolve to src/b/lib.tsp: {found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "same-named modules must not degrade to unknown: {found:#?}"
    );
}

#[test]
fn dynamic_imports_do_not_cross_match_same_named_modules() {
    let diagnostics = check(&[
        ("src/a/lib.tsp", "export const value: Number = 1"),
        ("src/b/lib.tsp", r#"export const value: String = "b""#),
        (
            "src/main.tsp",
            r#"
const moduleA = await import("./a/lib")
const moduleB = await import("./b/lib")

const a: Number = moduleA.value
const b: String = moduleB.value
const wrongA: String = moduleA.value
const wrongB: Number = moduleB.value
"#,
        ),
    ]);

    let found = messages(&diagnostics);
    let mismatches = found
        .iter()
        .filter(|(code, _)| code == "initializer-type-mismatch")
        .collect::<Vec<_>>();
    assert_eq!(
        mismatches.len(),
        2,
        "each awaited module must contribute exactly one mismatch: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `String`")
                && message.contains("received `Number`")),
        "moduleA.value must resolve to src/a/lib.tsp: {found:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|(_, message)| message.contains("expects `Number`")
                && message.contains("received `String`")),
        "moduleB.value must resolve to src/b/lib.tsp: {found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.to_lowercase().contains("unknown")),
        "awaited same-named modules must not degrade to unknown: {found:#?}"
    );
}
