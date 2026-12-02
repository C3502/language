use std::collections::HashSet;
use std::path::Path;

use tsp::ast::{EnumDeclaration, ExportKind, Statement, StatementKind, TypeNodeKind};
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

fn is_transparent(declaration: &EnumDeclaration) -> bool {
    declaration.annotations.iter().any(|annotation| {
        annotation
            .name
            .segments
            .last()
            .is_some_and(|segment| segment.name == "Transparent")
    })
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
    let mut transparent_members = Vec::new();
    for (specifier, text) in sources() {
        let path = declaration_path(specifier);
        let source_file = tsp::parse_syntax_for_path(text, &path)
            .unwrap_or_else(|diagnostics| panic!("{specifier}: {diagnostics:#?}"));
        let mut enums = Vec::new();
        collect_enums(&source_file.statements, &mut enums);
        for declaration in enums {
            let transparent = is_transparent(declaration);
            let tagged = declaration
                .members
                .iter()
                .any(|member| member.fields.is_some());
            if transparent {
                assert!(
                    declaration
                        .members
                        .iter()
                        .all(|member| { member.fields.is_none() && member.initializer.is_none() }),
                    "`{}` is transparent and cannot carry constants or payloads",
                    declaration.name.name
                );
                transparent_members.push((
                    declaration.name.name.clone(),
                    declaration
                        .members
                        .iter()
                        .map(|member| member.name.name.clone())
                        .collect::<Vec<_>>(),
                ));
            } else if tagged {
                assert!(
                    declaration
                        .members
                        .iter()
                        .all(|member| member.fields.is_some()),
                    "tagged enum `{}` must parenthesize every member",
                    declaration.name.name
                );
            } else {
                assert!(
                    declaration
                        .members
                        .iter()
                        .any(|member| member.initializer.is_some()),
                    "constant enum `{}` needs an explicit initializer",
                    declaration.name.name
                );
            }
        }
    }

    for (name, members) in [
        ("Union", vec!["A", "B"]),
        ("Optional", vec!["T", "undefined"]),
        ("Nullable", vec!["T", "null"]),
        ("Nullish", vec!["T", "null", "undefined"]),
        ("Awaitable", vec!["T", "Promise"]),
    ] {
        let (_, actual) = transparent_members
            .iter()
            .find(|(candidate, _)| candidate == name)
            .unwrap_or_else(|| panic!("missing transparent enum `{name}`"));
        assert_eq!(actual, &members, "transparent enum `{name}` members");
    }

    let async_source = source("std/async").expect("std/async source");
    assert!(async_source.contains("import { Transparent } from \"std\""));
    assert!(
        async_source.contains("@Transparent\nexport enum Awaitable<T, E extends Error = never>")
    );
}

#[test]
fn transparent_macro_declaration_preserves_both_target_categories() {
    let file = tsp::parse_syntax_for_path(source("std").unwrap(), "std/index.d.tsp").unwrap();
    let definition = file
        .statements
        .iter()
        .find_map(|statement| {
            let StatementKind::Export(export) = &statement.kind else {
                return None;
            };
            let ExportKind::Declaration(inner) = &export.kind else {
                return None;
            };
            let StatementKind::Macro(declaration) = &inner.kind else {
                return None;
            };
            (declaration.name.name == "Transparent").then_some(declaration)
        })
        .unwrap();
    let [parameter] = definition.type_parameters.as_slice() else {
        panic!("expected a target parameter")
    };
    let TypeNodeKind::Named { name, arguments } = &parameter.constraint.as_ref().unwrap().kind
    else {
        panic!("expected a union constraint")
    };
    assert_eq!(name.name, "Union");
    let names = arguments
        .iter()
        .map(|argument| match &argument.kind {
            TypeNodeKind::Named { name, .. } => name.name.as_str(),
            other => panic!("unexpected syntax category {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["InterfaceDeclaration", "EnumDeclaration"]);
    for ty in [&definition.parameters[0].type_node, &definition.return_type] {
        assert!(
            matches!(&ty.as_ref().unwrap().kind, TypeNodeKind::Named { name, arguments } if name.name == parameter.name.name && arguments.is_empty())
        );
    }
}

#[test]
fn imported_macro_target_unions_are_validated_in_their_defining_module() {
    let run = |alternative: &str, target: &str| {
        tsp::check_project_sources(&[
            ProjectSource::new("types.tsp", format!(
                "import type {{ InterfaceDeclaration as Face, EnumDeclaration as Enumeration }} from \"std/ast\"\n\
                 import {{ Transparent }} from \"std\"\n@Transparent export enum Targets {{ Face, {alternative} }}"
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
