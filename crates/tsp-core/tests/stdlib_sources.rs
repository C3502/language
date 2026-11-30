use std::collections::HashSet;
use std::path::{Path, PathBuf};

use tsp::project::{build_module_graph, ProjectSource};
use tsp::stdlib::module_exports;
use tsp::stdlib_sources::{source, sources, STDLIB_SOURCES};

fn repository_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/tsp-core must live two levels below the repository root")
}

fn declaration_path(specifier: &str) -> PathBuf {
    let stem = specifier.strip_prefix("std/").unwrap_or("index");
    Path::new("std").join(format!("{stem}.d.tsp"))
}

#[test]
fn all_embedded_sources_are_valid_declaration_files() {
    assert_eq!(STDLIB_SOURCES.len(), 6);
    for (specifier, text) in sources() {
        assert!(!text.trim().is_empty(), "{specifier} must not be empty");
        let path = declaration_path(specifier);
        let ast = tsp::parse_syntax_for_path(text, &path)
            .unwrap_or_else(|diagnostics| panic!("{specifier}: {diagnostics:#?}"));
        assert!(ast.is_declaration_file());
        let diagnostics = tsp::check_project_sources(&[ProjectSource::new(path, text)]);
        assert!(diagnostics.is_empty(), "{specifier}: {diagnostics:#?}");
    }
}

#[test]
fn npm_and_embedded_sources_are_byte_identical() {
    for (specifier, embedded) in sources() {
        let path = repository_root()
            .join("packages/stdlib")
            .join(declaration_path(specifier));
        let npm_source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        assert!(
            npm_source == embedded,
            "{specifier} differs from its embedded source"
        );
    }
}

#[test]
fn exported_names_match_frontend_stdlib_tables() {
    let modules = sources()
        .map(|(specifier, text)| ProjectSource::new(declaration_path(specifier), text))
        .collect::<Vec<_>>();
    let graph = build_module_graph(&modules);
    assert!(
        graph.parse_failures().is_empty(),
        "{:#?}",
        graph.parse_failures()
    );

    for (specifier, _) in sources() {
        let expected: HashSet<_> = module_exports(specifier)
            .unwrap_or_else(|| panic!("missing stdlib table for {specifier}"))
            .iter()
            .map(|item| item.name)
            .collect();
        let actual: HashSet<_> = graph
            .module(declaration_path(specifier))
            .unwrap_or_else(|| panic!("missing parsed module for {specifier}"))
            .exports
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(actual, expected, "export mismatch in {specifier}");
    }
}

#[test]
fn resolves_builtin_utility_and_binary_members_from_their_declarations() {
    let result = tsp::check(
        r#"
import { Math as Numeric } from "std/utils"
import * as Binary from "std/binary"

const root: Number = Numeric.sqrt(9)
const bytes: Binary.ArrayBuffer = new Binary.ArrayBuffer(8)
const view: Binary.DataView = new Binary.DataView(bytes)
const number: Number = view.getUint32(0)
const integer: BigInt = view.getBigInt64(0)
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);

    let result = tsp::check(
        r#"
import * as Utils from "std/utils"
import { ArrayBuffer, DataView } from "std/binary"

const result: String = Utils.Math.sqrt(9)
const data = new DataView(new ArrayBuffer(8))
const count: Number = data.getBigInt64(0)
"#,
    );
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|item| item.diagnostic.code.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("initializer-type-mismatch"),
            Some("initializer-type-mismatch")
        ],
        "{:#?}",
        result.diagnostics
    );

    let result = tsp::check(
        r#"
import type * as Utils from "std/utils"

let math: Utils.MathOperations
"#,
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|item| item.diagnostic.message.contains("Utils.MathOperations")),
        "{:#?}",
        result.diagnostics
    );
}

#[test]
fn source_lookup_uses_reserved_specifiers() {
    for (specifier, text) in sources() {
        assert_eq!(source(specifier), Some(text));
    }
    assert_eq!(source("std/missing"), None);
}

#[test]
fn same_named_declaration_file_cannot_define_the_builtin_transparent_macro() {
    let source = r#"
import type { InterfaceDeclaration } from "std/ast"

@Transparent
export interface Subject {
  value: Number
}

export macro Transparent(declaration: InterfaceDeclaration): InterfaceDeclaration
"#;
    let diagnostics =
        tsp::check_project_sources(&[ProjectSource::new(declaration_path("std"), source)]);
    assert!(
        diagnostics.iter().any(|entry| {
            entry.diagnostic.code.as_deref() == Some("macro-implementation-missing")
        }),
        "{diagnostics:#?}"
    );
}

#[test]
fn sources_express_confirmed_cross_module_and_protocol_contracts() {
    let index = source("std").expect("std source");
    assert!(index.contains("import type { Awaitable } from \"std/async\""));
    assert!(index.contains("import type { Iterable, Iterator } from \"std/collections\""));
    assert!(!index.contains("from \"std\""));
    assert!(index.contains("@Transparent\nexport interface Intersection"));
    for name in ["Number", "Boolean", "BigInt", "Symbol"] {
        assert!(
            index.contains(&format!("export declare class {name} {{")),
            "{name} must be declared as a class"
        );
    }
    assert!(index.contains("export declare class String {"));
    assert!(index.contains("static fromCharCode("));
    for legacy in [
        "interface StringMembers",
        "interface StringConversion",
        "interface StringStatics",
        "declare const String:",
    ] {
        assert!(
            !index.contains(legacy),
            "standard string type must not use `{legacy}`"
        );
    }

    let collections = source("std/collections").expect("std/collections source");
    assert!(collections
        .contains("extends Iterator<T, R, Output>, Iterable<T, R, Output>, Disposable<void>"));
    assert!(collections.contains("export enum IteratorResult<T, R = void>"));

    let async_source = source("std/async").expect("std/async source");
    assert!(async_source.contains("export enum Awaitable<T, E extends Error = never>"));
    assert!(async_source.contains("class AbortController implements Disposable<void>"));
    assert!(async_source.contains("dispose(): void"));
}
