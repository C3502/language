use std::collections::HashSet;
use std::path::Path;

use tsp::ast::{EnumCategory, EnumDeclaration, ExportKind, Statement, StatementKind};
use tsp::check;
use tsp::project::{build_module_graph, ProjectSource};
use tsp::stdlib_sources::{source, sources};

const OPERATOR_EXPORTS: &[&str] = &[
    "Addition",
    "Subtraction",
    "Multiplication",
    "Division",
    "Remainder",
    "Exponentiation",
    "Positive",
    "Negation",
    "LogicalNot",
    "BitwiseNot",
    "BitwiseAnd",
    "BitwiseOr",
    "BitwiseXor",
    "LeftShift",
    "RightShift",
    "UnsignedRightShift",
    "Equatable",
    "Comparable",
    "IndexReadable",
    "IndexWritable",
    "Ordering",
];

fn declaration_path(specifier: &str) -> String {
    let stem = specifier.strip_prefix("std/").unwrap_or("index");
    format!("std/{stem}.d.tsp")
}

fn collect_enums<'a>(statements: &'a [Statement], enums: &mut Vec<&'a EnumDeclaration>) {
    for statement in statements {
        let declaration = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    inner.as_ref()
                }
                _ => statement,
            },
            _ => statement,
        };
        match &declaration.kind {
            StatementKind::Enum(enum_declaration) => enums.push(enum_declaration),
            StatementKind::Namespace(namespace) => collect_enums(&namespace.body, enums),
            StatementKind::DeclareGlobal(declare_global) => {
                collect_enums(&declare_global.body, enums)
            }
            _ => {}
        }
    }
}

#[test]
fn operator_protocols_are_exported_only_from_std_operator() {
    let modules = sources()
        .map(|(specifier, text)| ProjectSource::new(declaration_path(specifier), text))
        .collect::<Vec<_>>();
    let graph = build_module_graph(&modules);
    assert!(
        graph.parse_failures().is_empty(),
        "{:#?}",
        graph.parse_failures()
    );

    let operator = graph
        .module(Path::new("std/operator.d.tsp"))
        .expect("std/operator declaration module");
    let operator_exports = operator
        .exports
        .iter()
        .map(|export| export.name.as_str())
        .collect::<HashSet<_>>();
    assert_eq!(
        operator_exports,
        OPERATOR_EXPORTS.iter().copied().collect::<HashSet<_>>()
    );

    let std = graph
        .module(Path::new("std/index.d.tsp"))
        .expect("std declaration module");
    let std_exports = std
        .exports
        .iter()
        .map(|export| export.name.as_str())
        .collect::<HashSet<_>>();
    for name in OPERATOR_EXPORTS {
        assert!(!std_exports.contains(name), "std must not export `{name}`");
    }

    let std_source = source("std").expect("std source");
    assert!(std_source.contains("import type { Equatable, IndexReadable } from \"std/operator\""));
    assert!(std_source.contains("export interface Hashable extends Equatable {"));

    let collections = source("std/collections").expect("std/collections source");
    assert!(
        collections.contains("import type { IndexReadable, IndexWritable } from \"std/operator\"")
    );
}

#[test]
fn enum_declarations_use_explicit_categories() {
    for (specifier, text) in sources() {
        let path = declaration_path(specifier);
        let source_file = tsp::parse_syntax_for_path(text, &path)
            .unwrap_or_else(|diagnostics| panic!("{specifier}: {diagnostics:#?}"));
        let mut enums = Vec::new();
        collect_enums(&source_file.statements, &mut enums);
        for declaration in enums {
            let tagged = declaration
                .members
                .iter()
                .any(|member| member.fields.is_some());
            if tagged {
                assert!(
                    declaration
                        .members
                        .iter()
                        .all(|member| member.fields.is_some()),
                    "tagged enum `{}` must parenthesize every member",
                    declaration.name.name
                );
            } else {
                assert_eq!(
                    declaration.category(),
                    EnumCategory::Constant,
                    "invalid constant members in `{}`",
                    declaration.name.name
                );
            }
        }
    }

    let std_source = source("std").expect("std source");
    for expected in [
        "export type Optional<T> = T | undefined",
        "export type Nullable<T> = T | null",
        "export type Nullish<T> = T | null | undefined",
    ] {
        assert!(std_source.contains(expected), "missing `{expected}` in std");
    }
    assert!(!std_source.contains("Transparent"));
    assert!(!std_source.contains("export type Union<A, B> = A | B"));
    assert!(!std_source.contains("export type Intersection<A, B> = A & B"));

    let async_source = source("std/async").expect("std/async source");
    assert!(!async_source.contains("Transparent"));
    assert!(async_source
        .contains("export type Awaitable<T, E extends Error = never> = T | Promise<T, E>"));
}

#[test]
fn imported_macro_target_unions_are_validated_in_their_defining_module() {
    let run = |alternative: &str, target: &str| {
        tsp::check_project_sources(&[
            ProjectSource::new("types.tsp", format!(
                "import type {{ InterfaceDeclaration as Face, EnumDeclaration as Enumeration }} from \"std/ast\"\n\
                 export type Targets = Face | {alternative}"
            )),
            ProjectSource::new("api.tsp", "export type { Targets as Allowed } from \"./types\""),
            ProjectSource::new("macro.tsp", "import type { Allowed } from \"./api\"\nexport macro Keep<T extends Allowed>(target: T): T { return target }"),
            ProjectSource::new("main.tsp", format!("import {{ Keep }} from \"./macro\"\n@Keep {target}")),
        ])
    };
    let allowed = run("Enumeration", "enum Color { Red = 0 }");
    assert!(allowed.is_empty(), "{allowed:#?}");
    let class = run("Enumeration", "class Other {}");
    assert!(
        class
            .iter()
            .any(|entry| entry.diagnostic.code.as_deref() == Some("macro-target-mismatch")),
        "{class:#?}"
    );
    let invalid = run("Number", "interface Shape {}");
    for code in ["macro-target-type", "macro-return-type"] {
        assert!(
            invalid
                .iter()
                .any(|entry| entry.path == Path::new("macro.tsp")
                    && entry.diagnostic.code.as_deref() == Some(code)),
            "{invalid:#?}"
        );
    }
}

#[test]
fn operator_protocols_and_hashable_resolve_from_their_declarations() {
    let result = check(
        r#"
import type { Addition, Comparable } from "std/operator"
import { Ordering } from "std/operator"
import type { Hashable } from "std"

class Value implements Addition<Value, Value>, Comparable<Value>, Hashable {
  constructor(public value: Number) {}

  add(operand: Value): Value {
    return new Value(this.value + operand.value)
  }

  compareTo(operand: Value): Ordering {
    if (this.value < operand.value) {
      return Ordering.Less
    }
    if (this.value > operand.value) {
      return Ordering.Greater
    }
    return Ordering.Equal
  }

  equals(operand: Value): Boolean {
    return this.value === operand.value
  }

  hashCode(): Number {
    return this.value
  }
}

const sum: Value = new Value(1) + new Value(2)
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn imported_transparent_std_enums_distribute_to_their_members() {
    let result = check(
        r#"
import type { Nullable, Nullish, Optional } from "std"
import type { Awaitable } from "std/async"
import { Promise } from "std/async"

function optional(): Optional<Number> {
  return undefined
}

function nullable(): Nullable<String> {
  return null
}

function nullish(): Nullish<Boolean> {
  return null
}

function awaitable(): Awaitable<Number> {
  return Promise.resolve(1)
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn std_does_not_reexport_operator_protocols() {
    for name in ["Equatable", "Addition", "Ordering"] {
        let result = check(&format!("import type {{ {name} }} from \"std\""));
        assert!(
            result.diagnostics.iter().any(|diagnostic| diagnostic
                .diagnostic
                .message
                .contains(&format!("does not export `{name}`"))),
            "std must not export `{name}`: {:#?}",
            result.diagnostics
        );
    }
}
