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
