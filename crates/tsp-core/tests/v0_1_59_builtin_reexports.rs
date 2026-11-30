use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsp::ast::{ExpressionKind, StatementKind};
use tsp::project::{build_module_graph_with_target, ProjectSource};
use tsp::{
    check_project_sources_with_target, expand_project_with_target, Architecture, CompilationTarget,
    EvaluationPhase, Platform,
};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "tsp-builtin-reexports-{}-{}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&root).expect("create temporary project");
        for (relative, source) in files {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().expect("file parent"))
                .expect("create module directory");
            fs::write(path, source).expect("write project file");
        }
        Self { root }
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn target(platform: Platform) -> CompilationTarget {
    CompilationTarget {
        platform,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    }
}

fn project_sources(files: &[(&str, &str)]) -> Vec<ProjectSource> {
    files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect()
}

#[test]
fn macro_bindings_survive_imports_and_reexports_without_becoming_runtime_values() {
    let files = [
        (
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }
export { Evaluation as Select } from "std"
"#,
        ),
        ("barrel.tsp", r#"export * from "./macros""#),
        (
            "main.tsp",
            r#"
import { Keep, Select } from "./barrel"
import * as Macros from "./barrel"
import * as Standard from "std"

@Keep
class Subject {}

function shadow(): Number {
  const Keep = 1
  const Select = 2
  return Keep + Select
}
"#,
        ),
    ];

    for (statement, name) in [
        ("const value = Keep", "Keep"),
        ("Keep()", "Keep"),
        ("new Select()", "Select"),
        ("const value = Macros.Keep", "Keep"),
        (r#"const value = Macros["Select"]"#, "Select"),
        ("new Standard.Evaluation()", "Evaluation"),
        ("type MacroType = typeof Keep", "Keep"),
        ("type MacroType = typeof Macros.Select", "Select"),
        ("type MacroType = typeof Standard.Evaluation", "Evaluation"),
    ] {
        let mut sources = project_sources(&files);
        sources[2] = ProjectSource::new("main.tsp", format!("{}\n{statement}", files[2].1));
        let diagnostics = check_project_sources_with_target(&sources, target(Platform::Windows));
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("{statement}: {diagnostics:#?}");
        };
        assert_eq!(diagnostic.path, std::path::Path::new("main.tsp"));
        assert_eq!(
            diagnostic.diagnostic.code.as_deref(),
            Some("macro-runtime-value"),
            "{statement}: {diagnostic:?}"
        );
        assert!(
            diagnostic.diagnostic.message.contains(&format!("`{name}`")),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn checks_local_macro_identity_even_before_its_declaration() {
    let diagnostics = tsp::check(
        r#"
import type { ClassDeclaration } from "std/ast"
const reference = Keep
macro Keep(node: ClassDeclaration): ClassDeclaration { return node }
"#,
    )
    .diagnostics;
    let [diagnostic] = diagnostics.as_slice() else {
        panic!("{diagnostics:#?}");
    };
    assert_eq!(diagnostic.code(), "macro-runtime-value");
}

#[test]
fn checks_and_expands_named_star_and_namespace_builtin_reexports() {
    let files = [
        (
            "barrel.d.tsp",
            r#"
export * from "./homonym"
export { Platform as SelectPlatform, PlatformTarget as OS } from "std"
export * from "std"
export * as Std from "std"
"#,
        ),
        (
            "homonym.tsp",
            r#"
import type { FunctionDeclaration } from "std/ast"
export macro SelectPlatform(declaration: FunctionDeclaration, platform: String): void {}
"#,
        ),
        ("public.d.tsp", r#"export * from "./barrel""#),
        (
            "main.tsp",
            r#"
import { SelectPlatform as Select, OS, Platform, PlatformTarget } from "./public"
import * as API from "./public"

@Select(OS.Windows)
function named(): Number { return 1 }
function named(): Number { return 0 }

@Platform(PlatformTarget.Windows)
function star(): Number { return 1 }
function star(): Number { return 0 }

@API.Std.Platform(API.Std.PlatformTarget.Windows)
@API.Std.Architecture(API.Std.ArchitectureTarget.X64)
function namespaced(): Number { return 1 }
function namespaced(): Number { return 0 }
"#,
        ),
    ];
    let project = TempProject::new(&files);
    let sources = project_sources(&files);
    for (platform, expected) in [(Platform::Windows, "1"), (Platform::Linux, "0")] {
        let target = target(platform);
        let diagnostics = check_project_sources_with_target(&sources, target);
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");

        let expanded = expand_project_with_target(&project.root, "main.tsp", target)
            .expect("expand file with reexported builtins");
        let functions = expanded
            .statements
            .iter()
            .filter_map(|statement| {
                let StatementKind::Function(function) = &statement.kind else {
                    return None;
                };
                let StatementKind::Return(return_statement) = &function.body.statements[0].kind
                else {
                    panic!("expected return statement in {}", function.name.name);
                };
                let returned = return_statement.argument.as_ref().expect("return value");
                let ExpressionKind::NumberLiteral(value) = &returned.kind else {
                    panic!("expected numeric return value");
                };
                Some((function.name.name.as_str(), value.as_str()))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            functions,
            [
                ("named", expected),
                ("star", expected),
                ("namespaced", expected)
            ]
        );
    }
}

#[test]
fn preserves_meta_annotation_rules_in_defining_and_importing_modules() {
    let files = [
        ("stdlib.d.tsp", r#"export * as Builtins from "std""#),
        (
            "barrel.d.tsp",
            r#"export { Builtins as Annotations } from "./stdlib""#,
        ),
        (
            "labels.tsp",
            r#"
import { Annotations as A } from "./barrel"

@A.Target(A.AnnotationTarget.ClassDeclaration)
@A.Retention(A.RetentionPolicy.Binary)
@A.Repeatable
@A.Inherited
export annotation Label {}

@Label
@Label
class Local {}
"#,
        ),
        (
            "main.tsp",
            r#"
import { Label } from "./labels"

@Label
@Label
class Imported {}

@Label
function wrongTarget(): void {}
"#,
        ),
    ];
    let diagnostics =
        check_project_sources_with_target(&project_sources(&files), target(Platform::Linux));
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0].path, PathBuf::from("main.tsp"));
    assert!(diagnostics[0]
        .diagnostic
        .message
        .contains("annotation `@Label` is not allowed on a function declaration"));
}

#[test]
fn reexported_evaluation_and_transparent_keep_their_special_checks() {
    let barrel = ProjectSource::new("barrel.d.tsp", r#"export * as Std from "std""#);
    let main = ProjectSource::new(
        "main.tsp",
        r#"
import { Std as S } from "./barrel"

@S.Evaluation(S.EvaluationTarget.CompileTime)
function value(): Number { return 3 }

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(value())
class Result {}
"#,
    );
    let target = target(Platform::Linux);
    let diagnostics = check_project_sources_with_target(&[barrel.clone(), main], target);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");

    let invalid = ProjectSource::new(
        "main.tsp",
        r#"
import { Std as S } from "./barrel"

@S.Transparent
interface Result { value: Number }
"#,
    );
    let diagnostics = check_project_sources_with_target(&[barrel, invalid], target);
    assert!(
        diagnostics
            .iter()
            .any(|entry| entry.diagnostic.message.contains("must have an empty body")),
        "{diagnostics:#?}"
    );
}

#[test]
fn conditional_import_macro_selects_dependencies_without_running_user_bodies() {
    let sources = project_sources(&[
        (
            "barrel.d.tsp",
            r#"
export * from "./homonym"
export { Platform, PlatformTarget } from "std"
"#,
        ),
        (
            "homonym.tsp",
            r#"
import type { ImportDeclaration } from "std/ast"
export macro Platform(declaration: ImportDeclaration, platform: String): void {}
"#,
        ),
        (
            "main.tsp",
            r#"
import { Platform as On, PlatformTarget as OS } from "./barrel"
@On(OS.Windows)
import "./windows"
"#,
        ),
        ("windows.tsp", ""),
    ]);
    for (platform, has_windows_import) in [(Platform::Windows, true), (Platform::Linux, false)] {
        let graph = build_module_graph_with_target(&sources, target(platform));
        assert!(graph.diagnostics().is_empty(), "{:#?}", graph.diagnostics());
        let main = graph.module("main.tsp").expect("linked entry");
        assert_eq!(
            main.static_dependencies
                .iter()
                .any(|dependency| dependency.specifier == "./windows"),
            has_windows_import,
        );
    }
}

#[test]
fn star_reexports_deduplicate_std_bindings_and_detect_user_homonyms() {
    let sources = project_sources(&[
        ("star.d.tsp", r#"export * from "std""#),
        ("named.d.tsp", r#"export { Platform } from "std""#),
        (
            "diamond.d.tsp",
            "export * from \"./star\"\nexport * from \"./named\"",
        ),
        ("user.tsp", "export annotation Platform {}"),
        (
            "ambiguous.d.tsp",
            "export * from \"./user\"\nexport * from \"./diamond\"",
        ),
        ("main.tsp", "import { Platform } from \"./ambiguous\""),
    ]);
    let graph = build_module_graph_with_target(&sources, target(Platform::Linux));
    let diamond = graph
        .module("diamond.d.tsp")
        .and_then(|module| module.export("Platform"))
        .expect("deduplicated std export");
    assert!(!diamond.ambiguous, "{diamond:?}");
    assert_eq!(diamond.origins.len(), 1);
    assert_eq!(graph.diagnostics().len(), 1, "{:#?}", graph.diagnostics());
    assert_eq!(
        graph.diagnostics()[0].diagnostic.code.as_deref(),
        Some("ambiguous-export")
    );
}

#[test]
fn builtin_annotations_require_value_bindings_to_the_canonical_declarations() {
    let sources = project_sources(&[
        (
            "barrel.d.tsp",
            r#"
export { Platform, PlatformTarget, AnnotationTarget } from "std"
export { Target, PlatformTarget as UserPlatformTarget } from "./user"
"#,
        ),
        (
            "user.tsp",
            r#"
export annotation Target {}
export enum PlatformTarget { Windows = "windows" }
"#,
        ),
        (
            "fake-enum.tsp",
            r#"
import { Platform, UserPlatformTarget as PlatformTarget } from "./barrel"
@Platform(PlatformTarget.Windows)
function selected(): Number { return 1 }
"#,
        ),
        (
            "type-only.tsp",
            r#"
import { Platform, type PlatformTarget } from "./barrel"
@Platform(PlatformTarget.Windows)
function selected(): Number { return 1 }
"#,
        ),
        (
            "fake-meta.tsp",
            r#"
import { Target, AnnotationTarget } from "./barrel"
@Target(AnnotationTarget.ClassDeclaration)
annotation Label {}
"#,
        ),
    ]);
    let diagnostics = check_project_sources_with_target(&sources, target(Platform::Windows));
    for (path, expected) in [
        ("fake-enum.tsp", "must be `PlatformTarget` enum values"),
        ("type-only.tsp", "must be `PlatformTarget` enum values"),
        ("fake-meta.tsp", "must refer to a built-in meta-annotation"),
    ] {
        assert!(
            diagnostics.iter().any(|entry| {
                entry.path == std::path::Path::new(path)
                    && entry.diagnostic.message.contains(expected)
            }),
            "expected {expected:?} in {path}: {diagnostics:#?}"
        );
    }
}

#[test]
fn filesystem_macro_loader_resolves_declaration_barrels() {
    for (barrel, reexport) in [
        (
            "barrel.d.tsp",
            r#"export { Rename } from "./implementation""#,
        ),
        (
            "barrel/index.d.tsp",
            r#"export { Rename } from "../implementation""#,
        ),
    ] {
        let project = TempProject::new(&[
            (barrel, reexport),
            (
                "implementation.tsp",
                r#"
import type { ClassDeclaration } from "std/ast"
export macro Rename(declaration: ClassDeclaration): ClassDeclaration {
  return quote { class Expanded {} }
}
"#,
            ),
            (
                "main.tsp",
                r#"
import { Rename } from "./barrel"
@Rename
class Original {}
"#,
            ),
        ]);
        let expanded =
            expand_project_with_target(&project.root, "main.tsp", target(Platform::Linux))
                .expect("expand user macro from a declaration barrel");
        assert!(expanded.statements.iter().any(
            |statement| matches!(&statement.kind, StatementKind::Class(class) if class.name.name == "Expanded")
        ));
    }
}
