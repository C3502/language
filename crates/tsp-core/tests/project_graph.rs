use std::path::{Path, PathBuf};

use tsp::project::{
    build_module_graph, build_module_graph_with_target, ExportKinds, ModuleDependencyKind,
    ModuleDependencyTarget, ProjectModuleGraph, ProjectSource,
};
use tsp::{Architecture, CompilationTarget, EvaluationPhase, Platform};

fn build(files: &[(&str, &str)]) -> ProjectModuleGraph {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    build_module_graph(&sources)
}

fn module<'a>(graph: &'a ProjectModuleGraph, path: &str) -> &'a tsp::project::ProjectModuleNode {
    graph
        .module(path)
        .unwrap_or_else(|| panic!("expected module `{path}` in graph"))
}

fn dependency_specifiers(dependencies: &[tsp::project::ModuleDependency]) -> Vec<&str> {
    dependencies
        .iter()
        .map(|dependency| dependency.specifier.as_str())
        .collect()
}

#[test]
fn separates_static_dynamic_and_type_query_dependencies() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
import { runtime } from "./runtime"
import type { Shape } from "./types"
export { value } from "./bridge"

const deferred = import("./deferred")
type Deferred = typeof import("./deferred-types")
"#,
        ),
        ("src/runtime.tsp", "export const runtime = 1"),
        ("src/types.tsp", "export interface Shape {}"),
        ("src/bridge.tsp", "export const value = 1"),
        ("src/deferred.tsp", "export const later = 1"),
        ("src/deferred-types.tsp", "export interface Later {}"),
    ]);

    let main = module(&graph, "src/main.tsp");
    assert!(!main.ast.statements.is_empty());
    assert_eq!(
        dependency_specifiers(&main.static_dependencies),
        ["./runtime", "./types", "./bridge", "./deferred-types"]
    );
    assert_eq!(
        main.static_dependencies
            .iter()
            .map(|dependency| dependency.kind)
            .collect::<Vec<_>>(),
        [
            ModuleDependencyKind::Static,
            ModuleDependencyKind::TypeOnly,
            ModuleDependencyKind::Static,
            ModuleDependencyKind::TypeQuery,
        ]
    );
    assert_eq!(
        dependency_specifiers(&main.dynamic_dependencies),
        ["./deferred"]
    );
    assert_eq!(
        main.dynamic_dependencies[0].target,
        ModuleDependencyTarget::Project(PathBuf::from("src/deferred.tsp"))
    );
    assert!(main
        .static_dependency_paths()
        .all(|path| { path != Path::new("src/deferred.tsp") }));
}

#[test]
fn macro_only_imports_follow_resolved_export_identities() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
import { Keep as Decorate, type Shape } from "./macros"
import { LocalMacro, type LocalMacro as LocalShape } from "./macros"
import { Alias as Named } from "./named"
import { Alias as Star } from "./star"
import Default from "./default"
import { Evaluation as Standard } from "std"
import { Alias as StandardForwarded } from "./standard"
import { Tools } from "./namespace"
import * as MacroNamespace from "./macros"
import type * as TypeNamespace from "./macros"
import {} from "./macros"
"#,
        ),
        (
            "src/macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
export interface Shape {}
export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }

interface Local {}
macro Local(node: ClassDeclaration): ClassDeclaration { return node }
export { Local as LocalMacro }
"#,
        ),
        (
            "src/named.tsp",
            r#"
import { Keep as Local } from "./macros"
export { Local as Alias }
"#,
        ),
        ("src/star.tsp", r#"export * from "./named""#),
        (
            "src/default.tsp",
            r#"export { Keep as default } from "./macros""#,
        ),
        (
            "src/standard.tsp",
            r#"export { Evaluation as Alias } from "std""#,
        ),
        ("src/namespace.tsp", r#"export * as Tools from "./macros""#),
    ]);
    assert!(
        graph.parse_failures().is_empty(),
        "{:?}",
        graph.parse_failures()
    );
    assert!(graph.diagnostics().is_empty(), "{:?}", graph.diagnostics());

    let main = module(&graph, "src/main.tsp");
    assert_eq!(
        main.static_dependencies
            .iter()
            .map(|dependency| (dependency.specifier.as_str(), dependency.kind))
            .collect::<Vec<_>>(),
        [
            ("./macros", ModuleDependencyKind::MacroOnly),
            ("./macros", ModuleDependencyKind::MacroOnly),
            ("./named", ModuleDependencyKind::MacroOnly),
            ("./star", ModuleDependencyKind::MacroOnly),
            ("./default", ModuleDependencyKind::MacroOnly),
            ("std", ModuleDependencyKind::MacroOnly),
            ("./standard", ModuleDependencyKind::MacroOnly),
            ("./namespace", ModuleDependencyKind::Static),
            ("./macros", ModuleDependencyKind::Static),
            ("./macros", ModuleDependencyKind::TypeOnly),
            ("./macros", ModuleDependencyKind::Static),
        ]
    );
    assert!(ModuleDependencyKind::MacroOnly.is_static());
    assert!(main
        .static_dependency_paths()
        .any(|path| path == Path::new("src/named.tsp")));
}

#[test]
fn reports_dynamic_import_resolution_and_path_errors() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
const present = import("./present")
const missing = import("./missing")
const bare = import("package-name")
const dynamic = import(userPath)
const standard = import("std/array")
"#,
        ),
        ("src/present.tsp", "export const value = 1"),
    ]);

    let main = module(&graph, "src/main.tsp");
    assert_eq!(
        dependency_specifiers(&main.dynamic_dependencies),
        ["./present", "./missing", "package-name", "std/array"]
    );
    assert_eq!(
        main.dynamic_dependencies[3].target,
        ModuleDependencyTarget::StandardLibrary
    );

    let codes = graph
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| diagnostic.diagnostic.code.as_deref())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"module-not-found"), "{codes:?}");
    assert!(codes.contains(&"unsupported-bare-module"), "{codes:?}");
    assert!(
        codes.contains(&"unsupported-dynamic-import-path"),
        "{codes:?}"
    );
    assert!(
        !codes.contains(&"unsupported-standard-library"),
        "{codes:?}"
    );
}

#[test]
fn resolves_compile_time_static_dynamic_import_paths() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
const modulePath = "./dep"
const joined = "./de" + "p"
const parenthesized = import((("./dep")))
const template = import(`./dep`)
const constant = import(modulePath)
const concatenated = import("./de" + "p")
const throughConstant = import(joined)
const missingPath = "./missing"
const missing = import(missingPath)
let runtimePath = "./dep"
const fromRuntime = import(runtimePath)
function local(runtimePath: String) {
  return import(runtimePath)
}
"#,
        ),
        ("src/dep.tsp", "export const value = 1"),
    ]);

    let main = module(&graph, "src/main.tsp");
    assert_eq!(
        dependency_specifiers(&main.dynamic_dependencies),
        ["./dep", "./dep", "./dep", "./dep", "./dep", "./missing",],
        "{:?}",
        graph.diagnostics()
    );
    assert!(main.dynamic_dependencies[..5]
        .iter()
        .all(|dependency| dependency.target
            == ModuleDependencyTarget::Project(PathBuf::from("src/dep.tsp"))));
    assert_eq!(
        main.dynamic_dependencies[5].target,
        ModuleDependencyTarget::Unresolved
    );

    let path_errors = graph
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("unsupported-dynamic-import-path")
        })
        .count();
    assert_eq!(path_errors, 2, "{:?}", graph.diagnostics());
    assert!(graph
        .diagnostics()
        .iter()
        .any(|diagnostic| { diagnostic.diagnostic.code.as_deref() == Some("module-not-found") }));
}

#[test]
fn resolves_static_template_interpolations_in_dynamic_import_paths() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
const stem = "de"
const templatePath = `./${stem}p`
const fromTemplate = import(`\x2e/${stem}${"p"}`)

let runtimeStem = "runtime"
const runtimePath = `./${runtimeStem}`
function load(stem: String) {
  const runtimeStem = "other"
  const fromConstant = import(templatePath)
  const fromRuntime = import(runtimePath)
}

const cycle = `./${cycle}`
const fromCycle = import(cycle)
"#,
        ),
        ("src/dep.tsp", "export const value = 1"),
    ]);

    let main = module(&graph, "src/main.tsp");
    assert_eq!(
        dependency_specifiers(&main.dynamic_dependencies),
        ["./dep", "./dep"],
        "{:?}",
        graph.diagnostics()
    );
    assert!(main.dynamic_dependencies.iter().all(|dependency| {
        dependency.target == ModuleDependencyTarget::Project(PathBuf::from("src/dep.tsp"))
    }));
    let codes = graph
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.diagnostic.code.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(codes, [Some("unsupported-dynamic-import-path"); 2]);
}

#[test]
fn exposes_namespace_import_targets() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
import * as Models from "./models"
import type * as Types from "./types"
import * as Missing from "./missing"
import * as Std from "std/array"
"#,
        ),
        ("src/models.tsp", "export const value = 1"),
        ("src/types.tsp", "export interface Shape {}"),
    ]);

    let main = module(&graph, "src/main.tsp");
    let imports = main
        .namespace_imports
        .iter()
        .map(|import| {
            (
                import.local.as_str(),
                import.type_only,
                import.target.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        imports,
        [
            (
                "Models",
                false,
                ModuleDependencyTarget::Project(PathBuf::from("src/models.tsp"))
            ),
            (
                "Types",
                true,
                ModuleDependencyTarget::Project(PathBuf::from("src/types.tsp"))
            ),
            ("Missing", false, ModuleDependencyTarget::Unresolved),
            ("Std", false, ModuleDependencyTarget::StandardLibrary),
        ]
    );
}

#[test]
fn namespace_export_table_tracks_kinds_default_and_ambiguity() {
    let graph = build(&[
        ("src/main.tsp", "export * from \"./barrel\""),
        (
            "src/barrel.tsp",
            r#"
export * from "./left"
export * from "./right"
export { default } from "./left"
export * as Names from "./left"
"#,
        ),
        (
            "src/left.tsp",
            r#"
export default 1
export const shared = 1
export interface Type {}
"#,
        ),
        ("src/right.tsp", "export const shared = 2"),
    ]);

    let barrel = module(&graph, "src/barrel.tsp");
    let shared = barrel.export("shared").expect("shared export");
    assert!(shared.ambiguous);
    assert_eq!(shared.kinds, ExportKinds::VALUE);
    assert_eq!(
        shared
            .origins
            .iter()
            .map(|origin| origin.module.clone())
            .collect::<Vec<_>>(),
        [
            PathBuf::from("src/left.tsp"),
            PathBuf::from("src/right.tsp")
        ]
    );

    let default = barrel.export("default").expect("explicit default export");
    assert!(!default.ambiguous);
    assert_eq!(default.kinds, ExportKinds::VALUE);
    assert_eq!(default.origins[0].module, PathBuf::from("src/left.tsp"));

    let ty = barrel.export("Type").expect("type export");
    assert!(!ty.ambiguous);
    assert_eq!(ty.kinds, ExportKinds::TYPE);

    let namespace = barrel.export("Names").expect("namespace reexport");
    assert_eq!(namespace.kinds, ExportKinds::BOTH);

    let main = module(&graph, "src/main.tsp");
    assert!(main.export("default").is_none());
    assert!(main.export("Names").is_some());
}

#[test]
fn explicit_export_disambiguates_star_exports() {
    let graph = build(&[
        (
            "src/barrel.tsp",
            r#"
export * from "./left"
export * from "./right"
export const shared = 3
"#,
        ),
        ("src/left.tsp", "export const shared = 1"),
        ("src/right.tsp", "export const shared = 2"),
    ]);

    let shared = module(&graph, "src/barrel.tsp")
        .export("shared")
        .expect("explicit shared export");
    assert!(!shared.ambiguous);
    assert_eq!(
        shared
            .origins
            .iter()
            .map(|origin| origin.module.clone())
            .collect::<Vec<_>>(),
        [PathBuf::from("src/barrel.tsp")]
    );
}

#[test]
fn export_kinds_do_not_depend_on_declaration_order() {
    let graph = build(&[(
        "src/main.tsp",
        r#"
export { later, Shape }
export const later = 1
export interface Shape {}
"#,
    )]);

    let main = module(&graph, "src/main.tsp");
    assert_eq!(main.export("later").unwrap().kinds, ExportKinds::VALUE);
    assert_eq!(main.export("Shape").unwrap().kinds, ExportKinds::TYPE);
}

#[test]
fn collects_global_extensions_from_static_compile_dependencies_only() {
    let graph = build(&[
        (
            "src/main.tsp",
            r#"
import "./runtime-global"
import type { Contract } from "./type-global"
const deferred = import("./dynamic-global")
"#,
        ),
        (
            "src/runtime-global.tsp",
            r#"
declare global {
  interface Number {
    isEven(): Boolean { return true }
  }
}
"#,
        ),
        (
            "src/type-global.tsp",
            r#"
export interface Contract {}
declare global {
  interface String {
    typeOnlyExtension(): Boolean { return true }
  }
}
"#,
        ),
        (
            "src/dynamic-global.tsp",
            r#"
type Loaded = typeof import("./dynamic-type-global")
declare global {
  interface Boolean {
    dynamicOnlyExtension(): Boolean { return true }
  }
}
"#,
        ),
        (
            "src/dynamic-type-global.tsp",
            r#"
declare global {
  interface Object {
    dynamicTypeOnlyExtension(): Boolean { return true }
  }
}
"#,
        ),
    ]);

    let names = graph
        .global_extensions()
        .iter()
        .map(|extension| {
            (
                extension.name(),
                extension.module.clone(),
                extension.has_default_implementation(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            ("Number", PathBuf::from("src/runtime-global.tsp"), true),
            ("String", PathBuf::from("src/type-global.tsp"), true),
        ]
    );
    assert_eq!(
        graph.global_extensions_for("src/runtime-global.tsp").len(),
        1
    );
    assert!(graph
        .global_extensions_for("src/dynamic-global.tsp")
        .is_empty());
    assert!(graph
        .global_extensions_for("src/dynamic-type-global.tsp")
        .is_empty());
}

#[test]
fn detects_same_module_global_extension_conflicts_without_rejecting_overloads() {
    let graph = build(&[(
        "src/conflict.tsp",
        r#"
declare global {
  interface Number {
    value: Number
    convert(input: Number): String
  }
}

declare global {
  interface Number {
    value: String
    convert(input: Number): String
    convert(input: String): Number
  }
}
"#,
    )]);

    assert_eq!(graph.global_extension_conflicts().len(), 2);
    assert_eq!(
        graph
            .global_extension_conflicts()
            .iter()
            .map(|conflict| conflict.member.as_str())
            .collect::<Vec<_>>(),
        ["value", "convert"]
    );
    assert_eq!(
        graph
            .diagnostics()
            .iter()
            .filter(|diagnostic| {
                diagnostic.diagnostic.code.as_deref() == Some("global-extension-conflict")
            })
            .count(),
        2
    );
}

#[test]
fn handles_module_cycles_without_panicking() {
    let graph = build(&[
        (
            "src/a.tsp",
            r#"
import { b } from "./b"
export const a = 1
"#,
        ),
        (
            "src/b.tsp",
            r#"
import { a } from "./a"
export const b = 2
"#,
        ),
    ]);

    assert_eq!(
        module(&graph, "src/a.tsp").export("a").unwrap().kinds,
        ExportKinds::VALUE
    );
    assert_eq!(
        module(&graph, "src/b.tsp").export("b").unwrap().kinds,
        ExportKinds::VALUE
    );
}

#[test]
fn conditional_imports_only_enter_the_matching_module_graph() {
    let sources = [
        ProjectSource::new(
            "src/main.tsp",
            r#"
import { Platform, PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
import "./windows"

@Platform(PlatformTarget.Windows)
import { Keep } from "./macros"
"#,
        ),
        ProjectSource::new(
            "src/macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }
"#,
        ),
    ];
    let windows_target = CompilationTarget {
        platform: Platform::Windows,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    let linux_target = CompilationTarget {
        platform: Platform::Linux,
        ..windows_target
    };

    let windows = build_module_graph_with_target(&sources, windows_target);
    let windows_dependencies = &module(&windows, "src/main.tsp").static_dependencies;
    assert_eq!(
        dependency_specifiers(windows_dependencies),
        ["std", "./windows", "./macros"]
    );
    assert_eq!(
        windows_dependencies[2].kind,
        ModuleDependencyKind::MacroOnly
    );

    let linux = build_module_graph_with_target(&sources, linux_target);
    assert_eq!(
        dependency_specifiers(&module(&linux, "src/main.tsp").static_dependencies),
        ["std"]
    );
}
