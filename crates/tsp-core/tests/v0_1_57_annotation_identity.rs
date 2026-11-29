use tsp::project::ProjectSource;
use tsp::{
    check, check_project_sources_with_target, check_with_target, Architecture, CheckDiagnostic,
    CompilationTarget, EvaluationPhase, Platform,
};

fn target(platform: Platform) -> CompilationTarget {
    CompilationTarget {
        platform,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    }
}

fn project_codes(sources: &[ProjectSource], target: CompilationTarget) -> Vec<(String, String)> {
    check_project_sources_with_target(sources, target)
        .into_iter()
        .map(|diagnostic| {
            let code = diagnostic
                .diagnostic
                .code
                .clone()
                .unwrap_or_else(|| diagnostic.phase.label().to_owned());
            (code, diagnostic.diagnostic.message)
        })
        .collect()
}

fn codes(result: tsp::CheckResult) -> Vec<String> {
    result
        .diagnostics
        .into_iter()
        .map(|diagnostic: CheckDiagnostic| diagnostic.code().to_owned())
        .collect()
}

#[test]
fn unknown_annotations_and_macros_are_rejected() {
    for annotation in ["@Unknown", "@Unknown(1)", "@Tools.Unknown"] {
        let result = check(&format!("{annotation}\nclass C {{}}"));
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code() == "unknown-annotation"),
            "{annotation}: {:?}",
            result
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.diagnostic.to_string())
                .collect::<Vec<_>>()
        );
    }

    let result = check(
        r#"
import { AnnotationTarget } from "std"

@Target(AnnotationTarget.ClassDeclaration)
annotation ClassOnly {
  constructor(public value: Number) {}
}

@ClassOnly(1)
class C {}
"#,
    );
    assert!(
        result
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code() != "unknown-annotation"),
        "{:?}",
        result.diagnostics
    );
}

#[test]
fn imported_annotations_keep_target_parameter_and_repeatability_rules() {
    let sources = [
        ProjectSource::new(
            "lib.tsp",
            r#"
import { AnnotationTarget } from "std"

@Target(AnnotationTarget.ClassDeclaration)
export annotation ClassOnly {
  constructor(public value: Number) {}
}

@Repeatable
export annotation Multi {
  constructor() {}
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { ClassOnly as C, Multi as M } from "./lib"

@C(1)
class Good {}

@C("wrong")
function wrongParameter(): void {}

@C(2)
function wrongTarget(): void {}

@M
@M
class Repeated {}

@C(3)
import { missing } from "./missing"
"#,
        ),
    ];
    let diagnostics = project_codes(&sources, target(Platform::Linux));
    let codes = diagnostics
        .iter()
        .map(|(code, _)| code.as_str())
        .collect::<Vec<_>>();
    assert!(
        codes.contains(&"annotation-parameter-type"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|(_, message)| {
            message.contains("annotation `@C` is not allowed on a function declaration")
        }),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|(_, message)| {
            message.contains("ordinary annotation `@C` cannot modify an import")
        }),
        "{diagnostics:?}"
    );
}

#[test]
fn target_meta_arguments_require_the_std_enum_identity() {
    let sources = [
        ProjectSource::new(
            "alias.tsp",
            r#"
import { AnnotationTarget as AT } from "std"
@Target(AT.ClassDeclaration)
export annotation ClassOnly {}
"#,
        ),
        ProjectSource::new(
            "namespace.tsp",
            r#"
import * as Std from "std"
@Target(Std.AnnotationTarget.FunctionDeclaration)
export annotation FunctionOnly {}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { ClassOnly } from "./alias"
import { FunctionOnly } from "./namespace"

@ClassOnly
class Good {}

@FunctionOnly
function good(): void {}

@FunctionOnly
class Wrong {}
"#,
        ),
    ];
    let diagnostics = project_codes(&sources, target(Platform::Linux));
    assert!(
        diagnostics.iter().any(|(_, message)| {
            message.contains("annotation `@FunctionOnly` is not allowed on a class declaration")
        }),
        "{diagnostics:?}"
    );

    let bare = check(
        r#"
@Target(AnnotationTarget.ClassDeclaration)
annotation ClassOnly {}
"#,
    );
    assert!(
        bare.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code() == "validation-error"
                && diagnostic.diagnostic.message.contains("@Target")),
        "{:?}",
        bare.diagnostics
    );

    let local_fake = check(
        r#"
enum AnnotationTarget {
  ClassDeclaration,
}

@Target(AnnotationTarget.ClassDeclaration)
annotation ClassOnly {}
"#,
    );
    assert!(
        local_fake
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code() == "validation-error"
                && diagnostic.diagnostic.message.contains("@Target")),
        "{:?}",
        local_fake.diagnostics
    );
}

#[test]
fn builtin_macros_are_recognized_through_import_bindings_only() {
    let aliased = r#"
import { Platform as P } from "std/ast"
import { PlatformTarget as PT } from "std"

@P(PT.Windows)
function platformName(): Number {
  return "windows"
}
"#;
    assert_eq!(
        codes(check_with_target(aliased, target(Platform::Windows))),
        ["return-type-mismatch"]
    );
    assert!(codes(check_with_target(aliased, target(Platform::Linux))).is_empty());

    let namespaced = r#"
import * as Ast from "std/ast"
import * as Std from "std"

@Ast.Platform(Std.PlatformTarget.Windows)
function platformName(): Number {
  return "windows"
}
"#;
    assert_eq!(
        codes(check_with_target(namespaced, target(Platform::Windows))),
        ["return-type-mismatch"]
    );
    assert!(codes(check_with_target(namespaced, target(Platform::Linux))).is_empty());

    let bare = check_with_target(
        r#"
@Platform(PlatformTarget.Windows)
function platformName(): Number {
  return 1
}
"#,
        target(Platform::Windows),
    );
    assert_eq!(codes(bare), ["unknown-annotation"]);
}

#[test]
fn local_same_name_declarations_cannot_forge_builtin_macros() {
    let local_macro = r#"
macro Transparent(declaration: unknown): void {}

@Transparent
interface Subject {}
"#;
    assert_eq!(
        codes(check_with_target(local_macro, target(Platform::Linux))),
        ["macro-target-type"]
    );

    let local_annotation = r#"
annotation Transparent {}

@Transparent
interface Subject {}
"#;
    let diagnostics = codes(check_with_target(local_annotation, target(Platform::Linux)));
    assert!(
        diagnostics
            .iter()
            .all(|code| code != "transparent-interface-violation"),
        "{diagnostics:?}"
    );
}

#[test]
fn std_module_different_named_export_cannot_forge_builtin_macro() {
    let source = r#"
import { Annotation as Transparent } from "std/ast"

@Transparent
class Subject {}
"#;
    let diagnostics = codes(check_with_target(source, target(Platform::Linux)));
    assert!(
        diagnostics.iter().any(|code| code == "unknown-annotation"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|code| code != "transparent-interface-violation"),
        "{diagnostics:?}"
    );
}

#[test]
fn invalid_conditional_arguments_are_diagnosed_before_filtering() {
    let source = r#"
import { Platform } from "std/ast"

@Platform("windows")
function platformName(): Number {
  return 1
}
"#;
    let diagnostics = codes(check_with_target(source, target(Platform::Linux)));
    assert_eq!(diagnostics, ["validation-error"]);

    let sources = [ProjectSource::new(
        "main.tsp",
        r#"
import { Platform } from "std/ast"

@Platform("windows")
import { open } from "./missing"
"#,
    )];
    let diagnostics = project_codes(&sources, target(Platform::Linux));
    assert!(
        diagnostics
            .iter()
            .any(|(_, message)| message.contains("PlatformTarget")),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|(code, _)| code != "module-not-found"),
        "{diagnostics:?}"
    );
}

#[test]
fn conditional_groups_require_consistent_export_visibility() {
    let source = r#"
import { Platform } from "std/ast"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
export function platformName(): Number {
  return 1
}

@Platform(PlatformTarget.Linux)
function platformName(): Number {
  return 2
}
"#;
    let diagnostics = codes(check_with_target(source, target(Platform::Linux)));
    assert_eq!(diagnostics, ["conditional-implementation-access-mismatch"]);
}
