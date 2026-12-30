//! End-to-end package-system tests: module graph loading, four-step
//! resolution, strict `exports` encapsulation, ghost-dependency rejection,
//! multi-version nominal type isolation, and layered implementation links.

use tsp_diagnostics::Severity;

use crate::check::check_project;
use crate::module_graph::{MemoryFs, ModuleGraph, ModuleSource};
use crate::package::PackageIdentity;
use crate::ty::Type;
use crate::TypeCheckOutput;

fn fs_with(files: &[(&str, &str)]) -> MemoryFs {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    fs
}

fn error_messages(output: &TypeCheckOutput) -> Vec<String> {
    output
        .all_diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_clean(output: &TypeCheckOutput) {
    let errors = error_messages(output);
    assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
}

fn assert_error_contains(output: &TypeCheckOutput, needle: &str) {
    let errors = error_messages(output);
    assert!(
        errors.iter().any(|message| message.contains(needle)),
        "expected an error containing `{needle}`, got: {errors:#?}"
    );
}

fn module_path(output: &TypeCheckOutput, module: crate::ModuleId) -> &str {
    &output.analysis.modules.module(module).path
}

fn nominal_symbol(output: &TypeCheckOutput, ty: crate::ty::TypeId) -> crate::SymbolId {
    match output.world.arena.get(ty) {
        Type::Nominal { symbol, .. } => *symbol,
        other => panic!("expected a nominal type, got {other:?}"),
    }
}

fn entry_value_symbol(output: &TypeCheckOutput, name: &str) -> crate::SymbolId {
    let entry = output.analysis.modules.entry;
    let scope = output.analysis.module_scopes[&entry];
    output
        .analysis
        .symbols
        .lookup_value_in_scope(scope, name)
        .unwrap_or_else(|| panic!("`{name}` is declared in the entry module"))
}

fn binding_nominal(output: &TypeCheckOutput, name: &str) -> crate::SymbolId {
    let symbol = entry_value_symbol(output, name);
    let ty = output
        .checked
        .binding_types
        .get(&symbol)
        .copied()
        .unwrap_or_else(|| panic!("`{name}` has an inferred binding type"));
    nominal_symbol(output, ty)
}

#[test]
fn package_modules_carry_identity_and_qualified_loader_keys() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/lib/tsp.json",
            r#"{
              "name": "@acme/lib",
              "version": "1.2.3",
              "exports": { ".": "./src/index.tsp" }
            }"#,
        ),
        (
            "/ws/packages/lib/src/index.tsp",
            "export const value: Int = 1;\n",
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
import { value } from "@acme/lib";
export const result: Int = value;
"#,
        ),
    ]);
    let graph = ModuleGraph::build("/ws/packages/app/src/main.tsp", &fs);
    assert!(
        !graph.diagnostics.has_errors(),
        "unexpected diagnostics: {:?}",
        graph.diagnostics.iter().collect::<Vec<_>>()
    );

    let entry = graph.module(graph.entry);
    assert_eq!(
        entry.package,
        Some(PackageIdentity::new("@acme/app", "0.1.0"))
    );
    assert_eq!(
        graph.by_key.get("file:/ws/packages/app/src/main.tsp"),
        None,
        "package modules must not use the bare file: key"
    );

    let lib = graph
        .module_by_path("/ws/packages/lib/src/index.tsp")
        .expect("library module is loaded");
    assert_eq!(
        lib.package,
        Some(PackageIdentity::new("@acme/lib", "1.2.3"))
    );
    assert_eq!(
        graph
            .by_key
            .get("pkg:@acme/lib@1.2.3:/ws/packages/lib/src/index.tsp"),
        Some(&lib.id)
    );
    assert_eq!(entry.implementation_source_path, None);
    assert!(graph.resolve_specifier(graph.entry, "@acme/lib").is_some());
}

#[test]
fn four_step_resolution_prefers_std_and_orders_relative_extensions() {
    let fs = fs_with(&[
        (
            "/pkg/tsp.json",
            r##"{
              "name": "@acme/pkg",
              "version": "1.0.0",
              "exports": { ".": "./src/main.tsp", "./sub/*": "./src/sub/*.tsp" },
              "imports": { "#internal/*": "./src/internal/*.tsp" },
              "dependencies": {}
            }"##,
        ),
        (
            "/pkg/src/main.tsp",
            r##"
import { value } from "std";
import { fromSource } from "./util";
import { fromDecl } from "./util.d.tsp";
import { internal } from "#internal/helpers";
import { subValue } from "@acme/pkg/sub/thing";

export const total: Int = value + fromSource + fromDecl + internal + subValue;
"##,
        ),
        ("/pkg/src/util.tsp", "export const fromSource: Int = 1;\n"),
        ("/pkg/src/util.d.tsp", "export const fromDecl: Int = 1;\n"),
        (
            "/pkg/src/internal/helpers.tsp",
            "export const internal: Int = 2;\n",
        ),
        (
            "/pkg/src/sub/thing.tsp",
            "export const subValue: Int = 3;\n",
        ),
        // A bare relative `std.tsp` must never shadow the standard library.
        ("/pkg/src/std.tsp", "export const value: Int = 99;\n"),
    ]);
    let graph = ModuleGraph::build("/pkg/src/main.tsp", &fs);
    assert!(
        !graph.diagnostics.has_errors(),
        "unexpected diagnostics: {:?}",
        graph.diagnostics.iter().collect::<Vec<_>>()
    );

    let std = graph
        .resolve_specifier(graph.entry, "std")
        .expect("std resolves to the standard library");
    assert_eq!(std, graph.std);

    let relative = graph
        .resolve_specifier(graph.entry, "./util")
        .expect("extension-less relative import resolves");
    assert_eq!(
        graph.module(relative).path,
        "/pkg/src/util.tsp",
        "source `.tsp` must win over `.d.tsp`"
    );

    let explicit_decl = graph
        .resolve_specifier(graph.entry, "./util.d.tsp")
        .expect("explicit `.d.tsp` import is exact");
    assert_eq!(graph.module(explicit_decl).path, "/pkg/src/util.d.tsp");

    let private = graph
        .resolve_specifier(graph.entry, "#internal/helpers")
        .expect("private alias resolves through `imports`");
    assert_eq!(graph.module(private).path, "/pkg/src/internal/helpers.tsp");

    let self_reference = graph
        .resolve_specifier(graph.entry, "@acme/pkg/sub/thing")
        .expect("package self-reference resolves via own exports");
    assert_eq!(graph.module(self_reference).path, "/pkg/src/sub/thing.tsp");
}

#[test]
fn private_import_misses_are_hard_errors_without_fallback() {
    let fs = fs_with(&[
        (
            "/pkg/tsp.json",
            r##"{
              "name": "@acme/pkg",
              "version": "1.0.0",
              "imports": { "#internal/*": "./src/internal/*.tsp" }
            }"##,
        ),
        (
            "/pkg/src/main.tsp",
            r##"
import { value } from "#missing";
export const total: Int = value;
"##,
        ),
        // A file matching the stripped name exists but must not be consulted.
        ("/pkg/src/missing.tsp", "export const value: Int = 1;\n"),
    ]);
    let output = check_project("/pkg/src/main.tsp", &fs);
    assert_error_contains(&output, "private import");
    assert_error_contains(&output, "not defined in `imports`");
}

#[test]
fn cross_package_exports_wildcards_and_layered_entries() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/lib/tsp.json",
            r#"{
              "name": "@acme/lib",
              "version": "1.0.0",
              "exports": {
                ".": "./src/index.tsp",
                "./utils/*": "./src/utils/*.tsp",
                "./typed": { "types": "./dist/typed.d.tsp", "source": "./src/typed.tsp" }
              }
            }"#,
        ),
        (
            "/ws/packages/lib/src/index.tsp",
            "export const root: Int = 1;\n",
        ),
        (
            "/ws/packages/lib/src/utils/strings.tsp",
            "export const trim: Int = 2;\n",
        ),
        (
            "/ws/packages/lib/dist/typed.d.tsp",
            "export function typed(value: Int): Int\n",
        ),
        (
            "/ws/packages/lib/src/typed.tsp",
            "export function typed(value: Int): Int { return value; }\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/lib": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"
import { root } from "@acme/lib";
import { trim } from "@acme/lib/utils/strings";
import { typed } from "@acme/lib/typed";

export const total: Int = root + trim + typed(3);
"#,
        ),
    ]);
    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_clean(&output);

    let modules = &output.analysis.modules;
    let typed_decl = modules
        .module_by_path("/ws/packages/lib/dist/typed.d.tsp")
        .expect("`types` layer is loaded");
    assert_eq!(
        typed_decl.implementation_source_path.as_deref(),
        Some("/ws/packages/lib/src/typed.tsp")
    );
    let implementation = modules
        .module_by_path("/ws/packages/lib/src/typed.tsp")
        .expect("paired `source` layer is loaded");
    assert_eq!(
        modules.default_implementation_module(typed_decl.id),
        Some(implementation.id)
    );
}

#[test]
fn strict_exports_reject_deep_imports() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/lib/tsp.json",
            r#"{
              "name": "@acme/lib",
              "version": "1.0.0",
              "exports": { ".": "./src/index.tsp" }
            }"#,
        ),
        (
            "/ws/packages/lib/src/index.tsp",
            "export const root: Int = 1;\n",
        ),
        (
            "/ws/packages/lib/src/internal.tsp",
            "export const secret: Int = 42;\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/lib": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"
import { secret } from "@acme/lib/src/internal.tsp";
export const leaked: Int = secret;
"#,
        ),
    ]);
    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_error_contains(&output, "not exported");
    assert_error_contains(&output, "deep imports");
    assert!(
        output
            .analysis
            .modules
            .module_by_path("/ws/packages/lib/src/internal.tsp")
            .is_none(),
        "internal module must not be loaded through a bypassed import"
    );
}

#[test]
fn ghost_dependencies_are_rejected_even_when_reachable() {
    // A → B → C, but A does not declare C; C also exists in the same workspace
    // as a sibling member. Both facts must not permit the import.
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/c/tsp.json",
            r#"{ "name": "@acme/c", "version": "1.0.0", "exports": { ".": "./src/index.tsp" } }"#,
        ),
        ("/ws/packages/c/src/index.tsp", "export const c: Int = 3;\n"),
        (
            "/ws/packages/b/tsp.json",
            r#"{
              "name": "@acme/b",
              "version": "1.0.0",
              "exports": { ".": "./src/index.tsp" },
              "dependencies": { "@acme/c": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/b/src/index.tsp",
            "export { c } from \"@acme/c\";\n",
        ),
        (
            "/ws/packages/a/tsp.json",
            r#"{
              "name": "@acme/a",
              "version": "1.0.0",
              "dependencies": { "@acme/b": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/a/src/main.tsp",
            r#"
import { c } from "@acme/c";
export const total: Int = c;
"#,
        ),
    ]);
    let output = check_project("/ws/packages/a/src/main.tsp", &fs);
    assert_error_contains(&output, "ghost dependencies");
    assert_error_contains(&output, "@acme/c");

    // The same graph with an explicit declaration resolves cleanly.
    let mut declared = fs.clone();
    declared.add(
        "/ws/packages/a/tsp.json",
        r#"{
          "name": "@acme/a",
          "version": "1.0.0",
          "dependencies": { "@acme/b": "^1.0.0", "@acme/c": "^1.0.0" }
        }"#,
    );
    let output = check_project("/ws/packages/a/src/main.tsp", &declared);
    assert_clean(&output);
}

fn token_workspace(shared_versions: &[(&str, &str, &str)]) -> MemoryFs {
    let mut fs = MemoryFs::new();
    fs.add(
        "/ws/tsp.json",
        r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
    );
    for (directory, version, token_body) in shared_versions {
        fs.add(
            format!("/ws/packages/{directory}/tsp.json"),
            format!(
                r#"{{ "name": "@acme/shared", "version": "{version}", "exports": {{ ".": "./src/index.tsp" }} }}"#
            ),
        );
        fs.add(
            format!("/ws/packages/{directory}/src/index.tsp"),
            format!("export class Token {{ {token_body} }}\n"),
        );
    }
    fs.add(
        "/ws/packages/a/tsp.json",
        r#"{
          "name": "@acme/a",
          "version": "1.0.0",
          "exports": { ".": "./src/index.tsp" },
          "dependencies": { "@acme/shared": "^1.0.0" }
        }"#,
    );
    fs.add(
        "/ws/packages/a/src/index.tsp",
        "export { Token } from \"@acme/shared\";\n",
    );
    fs.add(
        "/ws/packages/b/tsp.json",
        r#"{
          "name": "@acme/b",
          "version": "1.0.0",
          "exports": { ".": "./src/index.tsp" },
          "dependencies": { "@acme/shared": "^2.0.0" }
        }"#,
    );
    fs.add(
        "/ws/packages/b/src/index.tsp",
        "export { Token } from \"@acme/shared\";\n",
    );
    fs.add(
        "/ws/packages/app/tsp.json",
        r#"{
          "name": "@acme/app",
          "version": "1.0.0",
          "dependencies": { "@acme/a": "^1.0.0", "@acme/b": "^1.0.0" }
        }"#,
    );
    fs.add(
        "/ws/packages/app/src/main.tsp",
        r#"
import { Token as TokenA } from "@acme/a";
import { Token as TokenB } from "@acme/b";

const a: TokenA = new TokenA();
const b: TokenB = new TokenB();
const bad: TokenA = b;
export const contrast: TokenA = a;
"#,
    );
    fs
}

#[test]
fn incompatible_major_versions_are_isolated_nominal_types() {
    let fs = token_workspace(&[
        ("shared-v1", "1.0.0", "constructor() {}"),
        ("shared-v2", "2.0.0", "constructor() {}"),
    ]);

    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    let errors = error_messages(&output);
    assert!(
        errors
            .iter()
            .any(|message| message.contains("type mismatch")),
        "expected an incompatible-assignment type error, got: {errors:#?}"
    );

    let modules = &output.analysis.modules;
    let shared_v1 = modules
        .module_by_path("/ws/packages/shared-v1/src/index.tsp")
        .expect("shared v1 is loaded");
    let shared_v2 = modules
        .module_by_path("/ws/packages/shared-v2/src/index.tsp")
        .expect("shared v2 is loaded");
    assert_eq!(
        shared_v1.package,
        Some(PackageIdentity::new("@acme/shared", "1.0.0"))
    );
    assert_eq!(
        shared_v2.package,
        Some(PackageIdentity::new("@acme/shared", "2.0.0"))
    );
    assert_ne!(shared_v1.id, shared_v2.id);

    let symbol_v1 = binding_nominal(&output, "a");
    let symbol_v2 = binding_nominal(&output, "b");
    assert_ne!(
        symbol_v1, symbol_v2,
        "`Token` from different major versions must be distinct nominal types"
    );
}

#[test]
fn compatible_ranges_converge_and_share_nominal_identity() {
    let mut fs = token_workspace(&[
        ("shared-v1", "1.0.0", "constructor() {}"),
        ("shared-v1-2", "1.2.0", "constructor() {}"),
    ]);
    // Both `@acme/a` and `@acme/b` require a compatible `^1.x` range.
    fs.add(
        "/ws/packages/b/tsp.json",
        r#"{
          "name": "@acme/b",
          "version": "1.0.0",
          "exports": { ".": "./src/index.tsp" },
          "dependencies": { "@acme/shared": "^1.2.0" }
        }"#,
    );
    fs.add(
        "/ws/packages/app/src/main.tsp",
        r#"
import { Token as TokenA } from "@acme/a";
import { Token as TokenB } from "@acme/b";

const a: TokenA = new TokenA();
const b: TokenB = new TokenB();
const connected: TokenA = b;
export const contrast: TokenA = a;
"#,
    );

    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_clean(&output);

    let modules = &output.analysis.modules;
    let converged = modules
        .module_by_path("/ws/packages/shared-v1-2/src/index.tsp")
        .expect("compatible ranges converge onto 1.2.0");
    assert_eq!(
        converged.package,
        Some(PackageIdentity::new("@acme/shared", "1.2.0"))
    );
    assert!(
        modules
            .module_by_path("/ws/packages/shared-v1/src/index.tsp")
            .is_none(),
        "the older 1.0.0 member must not be loaded after convergence"
    );

    let symbol_a = binding_nominal(&output, "a");
    let symbol_b = binding_nominal(&output, "b");
    assert_eq!(
        symbol_a, symbol_b,
        "converged compatible versions must share one nominal type identity"
    );
}

#[test]
fn layered_types_source_export_links_without_explicit_annotation() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/lib/tsp.json",
            r#"{
              "name": "@acme/lib",
              "version": "1.0.0",
              "exports": {
                ".": { "types": "./dist/index.d.tsp", "source": "./src/impl.tsp" }
              }
            }"#,
        ),
        (
            "/ws/packages/lib/dist/index.d.tsp",
            "export function greet(name: String): String\n",
        ),
        (
            "/ws/packages/lib/src/impl.tsp",
            "export function greet(name: String): String { return name; }\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/lib": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"
import { greet } from "@acme/lib";
export const result: String = greet("hi");
"#,
        ),
    ]);
    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_clean(&output);

    let links = output.implementation_links();
    let link = links
        .iter()
        .find(|link| module_path(&output, link.decl_module) == "/ws/packages/lib/dist/index.d.tsp")
        .expect("layered export produces an implementation link");
    assert!(!link.explicit, "export pairing is a default link");
    assert_eq!(
        module_path(&output, link.target_module),
        "/ws/packages/lib/src/impl.tsp"
    );
}

#[test]
fn explicit_implementation_overrides_layered_export_source() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/lib/tsp.json",
            r#"{
              "name": "@acme/lib",
              "version": "1.0.0",
              "exports": {
                ".": { "types": "./dist/index.d.tsp", "source": "./src/impl.tsp" }
              }
            }"#,
        ),
        (
            "/ws/packages/lib/dist/index.d.tsp",
            r#"
import { Implementation } from "std"

@Implementation("./override.tsp")
export function greet(name: String): String
"#,
        ),
        (
            "/ws/packages/lib/dist/override.tsp",
            "export function greet(name: String): String { return \"override\"; }\n",
        ),
        (
            "/ws/packages/lib/src/impl.tsp",
            "export function greet(name: String): String { return name; }\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/lib": "^1.0.0" }
            }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"
import { greet } from "@acme/lib";
export const result: String = greet("hi");
"#,
        ),
    ]);
    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_clean(&output);

    let link = output
        .implementation_links()
        .iter()
        .find(|link| module_path(&output, link.decl_module) == "/ws/packages/lib/dist/index.d.tsp")
        .expect("explicitly linked declaration");
    assert!(
        link.explicit,
        "`@Implementation` must win over `exports.source`"
    );
    assert_eq!(
        module_path(&output, link.target_module),
        "/ws/packages/lib/dist/override.tsp"
    );
}

#[test]
fn workspace_member_dependency_spec_resolves_without_ghost_import() {
    let fs = fs_with(&[
        (
            "/ws/tsp.json",
            r#"{ "private": true, "workspace": { "members": ["packages/*"] } }"#,
        ),
        (
            "/ws/packages/shared/tsp.json",
            r#"{ "name": "@acme/shared", "version": "3.1.0", "exports": { ".": "./src/index.tsp" } }"#,
        ),
        (
            "/ws/packages/shared/src/index.tsp",
            "export const shared: Int = 7;\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
              "name": "@acme/app",
              "version": "1.0.0",
              "dependencies": { "@acme/shared": { "workspace": true } }
            }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"
import { shared } from "@acme/shared";
export const total: Int = shared;
"#,
        ),
    ]);
    let output = check_project("/ws/packages/app/src/main.tsp", &fs);
    assert_clean(&output);
    let shared = output
        .analysis
        .modules
        .module_by_path("/ws/packages/shared/src/index.tsp")
        .expect("workspace member is loaded");
    assert_eq!(
        shared.package,
        Some(PackageIdentity::new("@acme/shared", "3.1.0"))
    );
}

#[test]
fn memory_fs_list_dir_handles_relative_and_absolute_directories() {
    let fs = fs_with(&[
        ("packages/a/tsp.json", "{}"),
        ("packages/b/tsp.json", "{}"),
        ("/abs/file.tsp", ""),
    ]);
    assert_eq!(
        fs.list_dir("packages"),
        Some(vec!["a".to_string(), "b".to_string()])
    );
    assert_eq!(fs.list_dir("/abs"), Some(vec!["file.tsp".to_string()]));
    assert_eq!(fs.list_dir("/missing"), None);
}
