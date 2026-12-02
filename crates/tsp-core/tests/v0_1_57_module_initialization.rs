use std::path::PathBuf;

use tsp::project::{check_modules, ProjectSource};

fn check(files: &[(&str, &str)]) -> Vec<tsp::project::ProjectDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_modules(&sources)
}

fn tdz_diagnostics(files: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
    check(files)
        .into_iter()
        .filter(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some("module-tdz"))
        .map(|diagnostic| (diagnostic.path, diagnostic.diagnostic.message))
        .collect()
}

#[test]
fn reports_proven_tdz_in_import_cycle() {
    let diagnostics = tdz_diagnostics(&[
        (
            "src/a.tsp",
            r#"
import { b } from "./b"
export const a = b
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { a } from "./a"
export const b = a
"#,
        ),
        (
            "src/c.tsp",
            r#"
import { a } from "./a"
export const c = a
"#,
        ),
    ]);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let (path, message) = &diagnostics[0];
    assert_eq!(path, &PathBuf::from("src/b.tsp"));
    assert!(message.contains("`a`"), "{message}");
    assert!(message.contains("src/a.tsp"), "{message}");
    assert!(message.contains("temporal dead zone"), "{message}");
}

#[test]
fn allows_cycles_without_immediate_binding_reads() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import "./b"
export const value = 1
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { value } from "./a"
export function read() {
  return value
}
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn ignores_reads_in_conditional_branches() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import { selected } from "./b"
export const ready = true
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { ready } from "./a"
export const selected = false ? ready : 1
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn allows_normal_initialization_order() {
    let diagnostics = check(&[
        ("src/value.tsp", "export const value = 1"),
        (
            "src/middle.tsp",
            r#"
import { value } from "./value"
export const middle = value
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { middle } from "./middle"
export const result = middle
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn hoisted_functions_are_available_inside_cycles() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import { useA } from "./b"
export function a() {
  return 1
}
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { a } from "./a"
export const useA = a
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn reports_tdz_for_lexical_declarations() {
    for declaration in [
        "export const value = 1",
        "export let value = 1",
        "export class value {}",
        "export enum value { A = 0 }",
    ] {
        let diagnostics = tdz_diagnostics(&[
            (
                "src/a.tsp",
                &format!(
                    r#"
import {{ probe }} from "./b"
{declaration}
"#
                ),
            ),
            (
                "src/b.tsp",
                r#"
import { value } from "./a"
export const probe = value
"#,
            ),
        ]);

        assert_eq!(diagnostics.len(), 1, "{declaration}: {diagnostics:?}");
        assert_eq!(diagnostics[0].0, PathBuf::from("src/b.tsp"));
    }
}

#[test]
fn follows_runtime_reexports_to_the_original_binding() {
    let diagnostics = tdz_diagnostics(&[
        (
            "src/a.tsp",
            r#"
export { source as value } from "./b"
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { value } from "./a"
export const probe = value
export const source = 1
"#,
        ),
        (
            "src/main.tsp",
            r#"
import { probe } from "./b"
export const result = probe
"#,
        ),
    ]);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].0, PathBuf::from("src/b.tsp"));
    assert!(diagnostics[0].1.contains("`source`"), "{diagnostics:?}");
}

#[test]
fn reports_tdz_through_namespace_import() {
    let diagnostics = tdz_diagnostics(&[
        (
            "src/a.tsp",
            r#"
import { probe } from "./b"
export const value = 1
"#,
        ),
        (
            "src/b.tsp",
            r#"
import * as A from "./a"
export const probe = A.value
"#,
        ),
    ]);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].0, PathBuf::from("src/b.tsp"));
}

#[test]
fn type_only_edges_do_not_create_runtime_cycles() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import type { B } from "./b"
export const value = 1
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { value } from "./a"
export interface B {}
export const result = value
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn macro_only_edges_do_not_create_runtime_cycles() {
    let macros = r#"
import type { ClassDeclaration } from "std/ast"
import { ready } from "./main"

export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }
export const probe = ready
"#;

    for (declarations, has_runtime_edge) in [
        (r#"import { Keep as Decorate } from "./macros""#, false),
        (r#"export { Keep as Decorate } from "./macros""#, false),
        (r#"import { Keep, probe } from "./macros""#, true),
        (r#"import * as Macros from "./macros""#, true),
        (
            "import { Keep } from \"./macros\"\nimport \"./macros\"",
            true,
        ),
        (r#"export { Keep, probe } from "./macros""#, true),
        (r#"export * from "./macros""#, true),
        (r#"export * as Macros from "./macros""#, true),
    ] {
        let main = format!("{declarations}\nexport const ready: Number = 1");
        let diagnostics = check(&[("src/main.tsp", &main), ("src/macros.tsp", macros)]);
        if has_runtime_edge {
            let [diagnostic] = diagnostics.as_slice() else {
                panic!("{declarations}: {diagnostics:?}");
            };
            assert_eq!(diagnostic.path, PathBuf::from("src/macros.tsp"));
            assert_eq!(diagnostic.diagnostic.code.as_deref(), Some("module-tdz"));
            assert!(diagnostic.diagnostic.message.contains("`ready`"));
        } else {
            assert!(diagnostics.is_empty(), "{declarations}: {diagnostics:?}");
        }
    }
}
