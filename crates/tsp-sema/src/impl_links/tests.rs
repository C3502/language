//! Unit tests for declaration/implementation linking.
use super::*;
use crate::module_graph::{LinkMode, MemoryFs};
use crate::target::CompilationTarget;
use crate::{check_project, check_project_with_options, SemanticModel, TypeCheckOutput};

fn check_files(entry: &str, files: &[(&str, &str)]) -> TypeCheckOutput {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    check_project(entry, &fs)
}

fn check_files_with_mode(
    entry: &str,
    files: &[(&str, &str)],
    link_mode: LinkMode,
) -> TypeCheckOutput {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    check_project_with_options(entry, &fs, CompilationTarget::host(), link_mode)
}

fn model_with(entry: &str, files: &[(&str, &str)]) -> SemanticModel {
    let mut fs = MemoryFs::new();
    for (path, text) in files {
        fs.add(*path, *text);
    }
    SemanticModel::analyze_project(entry, &fs)
}

fn error_messages(output: &TypeCheckOutput) -> Vec<String> {
    output
        .all_diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == tsp_diagnostics::Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_has_error(output: &TypeCheckOutput, needle: &str) {
    let messages = error_messages(output);
    assert!(
        messages.iter().any(|message| message.contains(needle)),
        "expected an error containing `{needle}`, got: {messages:#?}"
    );
}

fn assert_no_errors(output: &TypeCheckOutput) {
    let messages = error_messages(output);
    assert!(messages.is_empty(), "unexpected errors: {messages:#?}");
}

fn span_text(output: &TypeCheckOutput, span: Span) -> String {
    let source = output.analysis.sources.get(span.source).text();
    source[span.start as usize..span.end as usize].to_string()
}

fn module_path(output: &TypeCheckOutput, module: ModuleId) -> String {
    output.analysis.modules.module(module).path.clone()
}

#[test]
fn implementation_annotation_is_exported_from_std_and_not_prelude() {
    assert!(!crate::stdlib::PRELUDE_NAMES.contains(&"Implementation"));
    assert!(crate::stdlib::PRELUDE_NAMES.contains(&"String"));

    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function greet(name: String): String
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export function greet(name: String): String { return name }
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    assert_eq!(output.implementation_links().len(), 1);
    let link = &output.implementation_links()[0];
    assert!(link.explicit);
    assert_eq!(span_text(&output, link.decl_span), "greet");
    assert_eq!(span_text(&output, link.target_span), "greet");
    assert_eq!(module_path(&output, link.decl_module), "/app/index.d.tsp");
    assert_eq!(module_path(&output, link.target_module), "/app/impl.tsp");
}

#[test]
fn implementation_annotation_requires_explicit_import() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
@Implementation("./impl.tsp")
export function greet(name: String): String
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export function greet(name: String): String { return name }
"#,
            ),
        ],
    );
    assert_has_error(&output, "cannot find annotation `Implementation`");
}

#[test]
fn implementation_annotation_rejected_in_normal_tsp() {
    let output = check_files(
        "/app/main.tsp",
        &[(
            "/app/main.tsp",
            r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function greet(name: String): String { return name }
"#,
        )],
    );
    assert_has_error(
        &output,
        "@Implementation is only allowed in .d.tsp declaration files",
    );
    assert!(output.implementation_links().is_empty());
}

#[test]
fn implementation_arguments_must_be_string_literals() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation(42)
export function a(): Int

@Implementation("./impl.tsp", 7)
export function b(): Int

@Implementation()
export function c(): Int
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export function a(): Int { return 1 }
export function b(): Int { return 1 }
export function c(): Int { return 1 }
"#,
            ),
        ],
    );
    assert_has_error(
        &output,
        "`@Implementation` path must be a compile-time string literal",
    );
    assert_has_error(
        &output,
        "`@Implementation` symbol must be a compile-time string literal",
    );
    assert_has_error(&output, "`@Implementation` expects 1 or 2 arguments");
}

#[test]
fn missing_target_file_reports_warning_at_path_argument() {
    let model = model_with(
        "/app/index.d.tsp",
        &[(
            "/app/index.d.tsp",
            r#"
import { Implementation } from "std"

@Implementation("./missing.tsp")
export function greet(): Int
"#,
        )],
    );
    assert!(
        !model.has_errors(),
        "unexpected errors: {:?}",
        model.diagnostics()
    );
    let diagnostics: Vec<_> = model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.message.contains("missing.tsp"))
        .collect();
    assert_eq!(
        diagnostics.len(),
        1,
        "expected one missing target warning, got: {diagnostics:?}"
    );
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.severity, tsp_diagnostics::Severity::Warning);
    assert_eq!(diagnostic.labels.len(), 1);
    assert!(diagnostic.labels[0].is_primary);
    // The diagnostic points at the string literal argument of `@Implementation`.
    let source = model.sources().get(diagnostic.labels[0].span.source).text();
    let span = diagnostic.labels[0].span;
    assert_eq!(
        &source[span.start as usize..span.end as usize],
        "\"./missing.tsp\""
    );
}

#[test]
fn missing_target_symbol_reports_error() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function greet(): Int
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export function hello(): Int { return 1 }
"#,
            ),
        ],
    );
    assert_has_error(&output, "has no declaration named `greet`");
    assert!(output.implementation_links().is_empty());
}

#[test]
fn function_overloads_match_one_to_one() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./format.tsp")
export function format(value: String): String

@Implementation("./format.tsp")
export function format(value: Int): String
"#,
            ),
            (
                "/app/format.tsp",
                r#"
export function format(value: Int): String { return "i" }
export function format(value: String): String { return value }
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    let links = output.implementation_links();
    assert_eq!(links.len(), 2);
    assert_ne!(links[0].target_span, links[1].target_span);
    assert_ne!(links[0].decl_span, links[1].decl_span);
    assert_eq!(span_text(&output, links[0].decl_span), "format");
    assert_eq!(span_text(&output, links[1].decl_span), "format");

    let decl_source = output
        .analysis
        .sources
        .get(links[0].decl_span.source)
        .text();
    let string_decl = decl_source.find("format(value: String)").unwrap();
    let int_decl = decl_source.find("format(value: Int)").unwrap();

    let target_source = output
        .analysis
        .sources
        .get(links[0].target_span.source)
        .text();
    let target_name_offset = "export function ".len();
    let string_target = target_source
        .find("export function format(value: String)")
        .unwrap()
        + target_name_offset;
    let int_target = target_source
        .find("export function format(value: Int)")
        .unwrap()
        + target_name_offset;

    let string_link = links
        .iter()
        .find(|link| link.decl_span.start as usize == string_decl)
        .expect("link for `format(value: String)`");
    assert_eq!(string_link.target_span.start as usize, string_target);
    let int_link = links
        .iter()
        .find(|link| link.decl_span.start as usize == int_decl)
        .expect("link for `format(value: Int)`");
    assert_eq!(int_link.target_span.start as usize, int_target);
}

#[test]
fn function_overload_signature_mismatch_reports_error() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./format.tsp")
export function format(value: String): String

@Implementation("./format.tsp")
export function format(value: Boolean): String
"#,
            ),
            (
                "/app/format.tsp",
                r#"
export function format(value: Int): String { return "i" }
export function format(value: String): String { return value }
"#,
            ),
        ],
    );
    assert_has_error(&output, "no compatible implementation overload");
}

#[test]
fn class_alias_implementation_and_member_mismatch() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./internal/client.tsp", "InternalClient")
export class HttpClient {
  connect(): Int
}
"#,
            ),
            (
                "/app/internal/client.tsp",
                r#"
export class InternalClient {
  connect(): Int { return 1 }
}
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    assert_eq!(output.implementation_links().len(), 1);
    assert!(output.implementation_links()[0].explicit);

    let mismatch = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./internal/client.tsp", "InternalClient")
export class HttpClient {
  connect(): Int
  close(): Int
}
"#,
            ),
            (
                "/app/internal/client.tsp",
                r#"
export class InternalClient {
  connect(): Int { return 1 }
}
"#,
            ),
        ],
    );
    assert_has_error(&mismatch, "missing member `close`");
}

#[test]
fn class_access_may_not_be_stricter_than_declaration() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export class Client {
  connect(): Int
}
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export class Client {
  private connect(): Int { return 1 }
}
"#,
            ),
        ],
    );
    assert_has_error(&output, "no compatible implementation overload");
}

#[test]
fn macro_const_and_let_links() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export macro twice(value: Int): Int

@Implementation("./impl.tsp")
export const VERSION: String

@Implementation("./impl.tsp")
export let counter: Int
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export macro twice(value: Int): Int { return value }
export const VERSION: String = "1"
export let counter: Int = 0
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    assert_eq!(output.implementation_links().len(), 3);

    let incompatible = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export macro twice(value: Int, other: Int): Int

@Implementation("./impl.tsp")
export const VERSION: Int
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export macro twice(value: Int): Int { return value }
export const VERSION: String = "1"
"#,
            ),
        ],
    );
    assert_has_error(&incompatible, "macro `twice` is not compatible");
    assert_has_error(
        &incompatible,
        "type of `VERSION` in `/app/impl.tsp` is not compatible",
    );
}

#[test]
fn same_directory_default_association() {
    let output = check_files(
        "/app/foo.d.tsp",
        &[
            (
                "/app/foo.d.tsp",
                r#"
export function foo(value: Int): Int
"#,
            ),
            (
                "/app/foo.tsp",
                r#"
export function foo(value: Int): Int { return value }
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    let links = output.implementation_links();
    assert_eq!(links.len(), 1);
    assert!(!links[0].explicit);
    let modules = output
        .analysis
        .modules
        .default_implementation_module(links[0].decl_module)
        .expect("default implementation module");
    assert_eq!(modules, links[0].target_module);
}

#[test]
fn explicit_implementation_overrides_default_and_aggregates() {
    let output = check_files(
        "/app/api.d.tsp",
        &[
            (
                "/app/api.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl/a.tsp")
export function a(): Int

@Implementation("./impl/b.tsp")
export function b(): Int
"#,
            ),
            (
                "/app/api.tsp",
                r#"
export function a(): Int { return 0 }
export function b(): Int { return 0 }
"#,
            ),
            (
                "/app/impl/a.tsp",
                r#"
export function a(): Int { return 1 }
"#,
            ),
            (
                "/app/impl/b.tsp",
                r#"
export function b(): Int { return 2 }
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    let links = output.implementation_links();
    assert_eq!(links.len(), 2);
    assert!(links.iter().all(|link| link.explicit));
    let decl_module = links[0].decl_module;
    let modules = output
        .analysis
        .modules
        .default_implementation_module(decl_module);
    assert!(modules.is_some());
    let mut linked = links
        .iter()
        .map(|link| link.target_module)
        .collect::<Vec<_>>();
    linked.sort();
    linked.dedup();
    assert_eq!(linked.len(), 2);
    let paths = linked
        .iter()
        .map(|module| module_path(&output, *module))
        .collect::<Vec<_>>();
    assert!(paths.contains(&"/app/impl/a.tsp".to_string()));
    assert!(paths.contains(&"/app/impl/b.tsp".to_string()));
    assert!(!paths.contains(&"/app/api.tsp".to_string()));

    let model = model_with(
        "/app/api.d.tsp",
        &[
            (
                "/app/api.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl/a.tsp")
export function a(): Int

@Implementation("./impl/b.tsp")
export function b(): Int
"#,
            ),
            (
                "/app/api.tsp",
                r#"
export function a(): Int { return 0 }
export function b(): Int { return 0 }
"#,
            ),
            (
                "/app/impl/a.tsp",
                r#"
export function a(): Int { return 1 }
"#,
            ),
            (
                "/app/impl/b.tsp",
                r#"
export function b(): Int { return 2 }
"#,
            ),
        ],
    );
    let declared = model.declaration_implementation_modules(decl_module);
    let mut declared_paths = declared
        .iter()
        .map(|module| model.modules().module(*module).path.clone())
        .collect::<Vec<_>>();
    declared_paths.sort();
    declared_paths.dedup();
    assert_eq!(
        declared_paths,
        vec!["/app/impl/a.tsp".to_string(), "/app/impl/b.tsp".to_string()]
    );
}

#[test]
fn pure_external_contract_has_no_links_or_errors() {
    let output = check_files(
        "/app/external.d.tsp",
        &[(
            "/app/external.d.tsp",
            r#"
export function nativeFn(value: Int): Int
export class NativeClass {
  run(): Int
}
"#,
        )],
    );
    assert_no_errors(&output);
    assert!(output.implementation_links().is_empty());
    let module = output.analysis.modules.entry;
    let model = model_with(
        "/app/external.d.tsp",
        &[(
            "/app/external.d.tsp",
            r#"
export function nativeFn(value: Int): Int
"#,
        )],
    );
    assert!(model.declaration_implementation_modules(module).is_empty());
}

#[test]
fn semantic_model_exposes_implementation_queries() {
    let model = model_with(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function greet(name: String): String
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export function greet(name: String): String { return name }
"#,
            ),
        ],
    );
    assert!(model.diagnostics().is_empty());
    assert_eq!(model.implementation_links().len(), 1);
    let link = &model.implementation_links()[0];
    assert_eq!(
        model.implementation_for_symbol(link.decl_symbol),
        Some(link)
    );
    assert_eq!(model.implementation_for_span(link.decl_span), Some(link));
    assert_eq!(
        model.declaration_implementation_modules(link.decl_module),
        vec![link.target_module]
    );
}

#[test]
fn export_default_declaration_links() {
    let output = check_files(
        "/app/index.d.tsp",
        &[
            (
                "/app/index.d.tsp",
                r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export default function greet(name: String): String
"#,
            ),
            (
                "/app/impl.tsp",
                r#"
export default function greet(name: String): String { return name }
"#,
            ),
        ],
    );
    assert_no_errors(&output);
    let links = output.implementation_links();
    assert_eq!(links.len(), 1);
    assert!(links[0].explicit);
    assert_eq!(
        module_path(&output, links[0].target_module),
        "/app/impl.tsp"
    );
}

fn layered_exports_fixture() -> Vec<(&'static str, &'static str)> {
    vec![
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
                    ".": { "types": "./dist/index.d.tsp", "source": "./src/index.tsp" }
                  }
                }"#,
        ),
        (
            "/ws/packages/lib/dist/index.d.tsp",
            r#"import { Implementation } from "std"

export function format(value: Int): String
export class Client { connect(): Int }

@Implementation("../src/impl.tsp")
export function custom(value: Int): Int
"#,
        ),
        (
            "/ws/packages/lib/src/index.tsp",
            r#"export function format(value: Int): String { return "int" }
export class Client { connect(): Int { return 1 } }
"#,
        ),
        (
            "/ws/packages/lib/src/impl.tsp",
            "export function custom(value: Int): Int { return value }\n",
        ),
        (
            "/ws/packages/app/tsp.json",
            r#"{
                  "name": "@acme/app",
                  "version": "1.0.0",
                  "dependencies": { "@acme/lib": { "workspace": true } }
                }"#,
        ),
        (
            "/ws/packages/app/src/main.tsp",
            r#"import { format, Client, custom } from "@acme/lib";

export const text: String = format(1);
export const client: Client = new Client();
export const value: Int = custom(2);
"#,
        ),
    ]
}

#[test]
fn contract_only_mode_skips_loading_linked_implementations() {
    let files = layered_exports_fixture();
    let entry = "/ws/packages/app/src/main.tsp";
    let mut fs = MemoryFs::new();
    for (path, text) in &files {
        fs.add(*path, *text);
    }

    let contract = check_project_with_options(
        entry,
        &fs,
        CompilationTarget::host(),
        LinkMode::ContractOnly,
    );
    assert_no_errors(&contract);
    assert!(contract.implementation_links().is_empty());

    let modules = &contract.analysis.modules;
    assert_eq!(modules.link_mode, LinkMode::ContractOnly);
    let declaration = modules
        .module_by_path("/ws/packages/lib/dist/index.d.tsp")
        .expect("the contract layer is still loaded");
    assert_eq!(
        declaration.implementation_source_path.as_deref(),
        Some("/ws/packages/lib/src/index.tsp"),
        "layered exports metadata is preserved without loading the source"
    );
    assert!(modules
        .module_by_path("/ws/packages/lib/src/index.tsp")
        .is_none());
    assert!(modules
        .module_by_path("/ws/packages/lib/src/impl.tsp")
        .is_none());
    let loaded: Vec<&str> = modules
        .iter()
        .filter(|module| !module.is_stdlib)
        .map(|module| module.path.as_str())
        .collect();
    assert!(!loaded.contains(&"/ws/packages/lib/src/index.tsp"));
    assert!(!loaded.contains(&"/ws/packages/lib/src/impl.tsp"));

    // The semantic model entry point exposes the same contract-only
    // snapshot.
    let model = SemanticModel::analyze_project_with_options(
        entry,
        &fs,
        CompilationTarget::host(),
        LinkMode::ContractOnly,
    );
    assert_eq!(model.modules().link_mode, LinkMode::ContractOnly);
    assert!(model.implementation_links().is_empty());
    assert!(model
        .modules()
        .module_by_path("/ws/packages/lib/src/index.tsp")
        .is_none());

    // Switching back to full linking loads every implementation and
    // rebuilds the complete link table.
    let full = check_project_with_options(
        entry,
        &fs,
        CompilationTarget::host(),
        LinkMode::FullImplementation,
    );
    assert_no_errors(&full);
    let links = full.implementation_links();
    assert_eq!(links.len(), 3, "links: {links:?}");
    let mut linked: Vec<(String, String, bool)> = links
        .iter()
        .map(|link| {
            (
                span_text(&full, link.decl_span),
                module_path(&full, link.target_module),
                link.explicit,
            )
        })
        .collect();
    linked.sort();
    assert_eq!(
        linked,
        vec![
            (
                "Client".to_string(),
                "/ws/packages/lib/src/index.tsp".to_string(),
                false
            ),
            (
                "custom".to_string(),
                "/ws/packages/lib/src/impl.tsp".to_string(),
                true
            ),
            (
                "format".to_string(),
                "/ws/packages/lib/src/index.tsp".to_string(),
                false
            ),
        ]
    );
}

#[test]
fn contract_only_mode_skips_same_stem_implementation_sibling() {
    let files = [
        ("/app/foo.d.tsp", "export function foo(): Int\n"),
        ("/app/foo.tsp", "export function foo(): Int { return 1 }\n"),
    ];

    let contract = check_files_with_mode("/app/foo.d.tsp", &files, LinkMode::ContractOnly);
    assert_no_errors(&contract);
    assert!(contract.implementation_links().is_empty());
    assert!(contract
        .analysis
        .modules
        .module_by_path("/app/foo.tsp")
        .is_none());

    let full = check_files_with_mode("/app/foo.d.tsp", &files, LinkMode::FullImplementation);
    assert_no_errors(&full);
    assert_eq!(full.implementation_links().len(), 1);
    assert_eq!(
        module_path(&full, full.implementation_links()[0].target_module),
        "/app/foo.tsp"
    );
}

#[test]
fn contract_only_mode_keeps_local_implementation_annotation_validation() {
    // `@Implementation` outside a declaration file stays an error.
    let output = check_files_with_mode(
        "/app/main.tsp",
        &[(
            "/app/main.tsp",
            r#"
import { Implementation } from "std"

@Implementation("./impl.tsp")
export function greet(name: String): String { return name }
"#,
        )],
        LinkMode::ContractOnly,
    );
    assert_has_error(
        &output,
        "@Implementation is only allowed in .d.tsp declaration files",
    );
    assert!(output.implementation_links().is_empty());

    // Argument count and literal shape are still checked locally.
    let malformed = check_files_with_mode(
        "/app/index.d.tsp",
        &[(
            "/app/index.d.tsp",
            r#"
import { Implementation } from "std"

@Implementation(42)
export function a(): Int

@Implementation()
export function b(): Int
"#,
        )],
        LinkMode::ContractOnly,
    );
    assert_has_error(
        &malformed,
        "`@Implementation` path must be a compile-time string literal",
    );
    assert_has_error(&malformed, "`@Implementation` expects 1 or 2 arguments");

    // A well-formed annotation pointing at an unloaded target must not
    // report a missing implementation module in contract-only mode.
    let unloaded = check_files_with_mode(
        "/app/index.d.tsp",
        &[(
            "/app/index.d.tsp",
            r#"
import { Implementation } from "std"

@Implementation("./missing.tsp")
export function greet(): Int
"#,
        )],
        LinkMode::ContractOnly,
    );
    assert_no_errors(&unloaded);
    assert!(unloaded.implementation_links().is_empty());
    assert!(unloaded
        .analysis
        .modules
        .module_by_path("/app/missing.tsp")
        .is_none());
}
