use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tsp::ast::*;
use tsp::tree_shake::{tree_shake_file, tree_shake_project, TreeShakeRoots};

fn parse_file(source: &str) -> SourceFile {
    tsp::parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "failed to parse tree-shaking fixture: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

fn parse_syntax_file(source: &str) -> SourceFile {
    tsp::parse_syntax(source).unwrap_or_else(|diagnostics| {
        panic!(
            "failed to parse tree-shaking fixture: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

fn binding_names(pattern: &BindingPattern) -> Vec<String> {
    let mut names = Vec::new();
    fn collect(pattern: &BindingPattern, names: &mut Vec<String>) {
        match pattern {
            BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => collect(pattern, names),
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => collect(&rest.pattern, names),
                    }
                }
            }
        }
    }
    collect(pattern, &mut names);
    names
}

fn inner_statement(statement: &Statement) -> &Statement {
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => inner,
            _ => statement,
        },
        _ => statement,
    }
}

fn top_function_names(file: &SourceFile) -> Vec<String> {
    file.statements
        .iter()
        .filter_map(|statement| match &inner_statement(statement).kind {
            StatementKind::Function(function) => Some(function.name.name.clone()),
            _ => None,
        })
        .collect()
}

fn top_function_overloads<'a>(file: &'a SourceFile, name: &str) -> Vec<&'a FunctionDeclaration> {
    file.statements
        .iter()
        .filter_map(|statement| match &inner_statement(statement).kind {
            StatementKind::Function(function) if function.name.name == name => Some(function),
            _ => None,
        })
        .collect()
}

fn top_class_names(file: &SourceFile) -> Vec<String> {
    file.statements
        .iter()
        .filter_map(|statement| match &inner_statement(statement).kind {
            StatementKind::Class(class) => Some(class.name.name.clone()),
            _ => None,
        })
        .collect()
}

fn find_class<'a>(file: &'a SourceFile, name: &str) -> Option<&'a ClassDeclaration> {
    file.statements
        .iter()
        .find_map(|statement| match &inner_statement(statement).kind {
            StatementKind::Class(class) if class.name.name == name => Some(class),
            _ => None,
        })
}

fn top_enum_names(file: &SourceFile) -> Vec<String> {
    file.statements
        .iter()
        .filter_map(|statement| match &inner_statement(statement).kind {
            StatementKind::Enum(enum_declaration) => Some(enum_declaration.name.name.clone()),
            _ => None,
        })
        .collect()
}

fn top_variable_names(file: &SourceFile) -> Vec<String> {
    let mut names = Vec::new();
    for statement in &file.statements {
        if let StatementKind::Variable(variable) = &inner_statement(statement).kind {
            for declarator in &variable.declarations {
                names.extend(binding_names(&declarator.pattern));
            }
        }
    }
    names
}

fn top_level_export_names(file: &SourceFile) -> Vec<String> {
    let mut names = Vec::new();
    for statement in &file.statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ExportKind::Declaration(inner) => {
                if let StatementKind::Function(function) = &inner.kind {
                    names.push(function.name.name.clone());
                } else if let StatementKind::Class(class) = &inner.kind {
                    names.push(class.name.name.clone());
                } else if let StatementKind::Enum(enum_declaration) = &inner.kind {
                    names.push(enum_declaration.name.name.clone());
                } else if let StatementKind::Variable(variable) = &inner.kind {
                    for declarator in &variable.declarations {
                        names.extend(binding_names(&declarator.pattern));
                    }
                }
            }
            ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                names.push("default".to_owned());
            }
            ExportKind::Named { specifiers, .. } => {
                for specifier in specifiers {
                    let name = specifier
                        .exported
                        .as_ref()
                        .map(|name| match name {
                            ModuleExportName::Identifier(identifier) => identifier.name.clone(),
                            ModuleExportName::String(string) => string.value.clone(),
                        })
                        .unwrap_or_else(|| match &specifier.local {
                            ModuleExportName::Identifier(identifier) => identifier.name.clone(),
                            ModuleExportName::String(string) => string.value.clone(),
                        });
                    names.push(name);
                }
            }
            ExportKind::All { .. } => {}
        }
    }
    names
}

fn class_member_names(class: &ClassDeclaration) -> Vec<String> {
    class
        .members
        .iter()
        .filter_map(|member| match &member.kind {
            ClassMemberKind::Field(field) => Some(member_name(&field.name)),
            ClassMemberKind::Method(method) => Some(member_name(&method.name)),
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                Some(member_name(&accessor.name))
            }
            ClassMemberKind::Constructor(_)
            | ClassMemberKind::IndexSignature(_)
            | ClassMemberKind::StaticBlock(_) => None,
        })
        .flatten()
        .collect()
}

fn member_name(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn has_imports(file: &SourceFile) -> bool {
    file.statements
        .iter()
        .any(|statement| matches!(statement.kind, StatementKind::Import(_)))
}

fn import_statements(file: &SourceFile) -> Vec<&ImportDeclaration> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Import(import) => Some(import),
            _ => None,
        })
        .collect()
}

fn declare_global_interface_methods(file: &SourceFile) -> Vec<String> {
    let mut names = Vec::new();
    for statement in &file.statements {
        let StatementKind::DeclareGlobal(declare_global) = &statement.kind else {
            continue;
        };
        for inner in &declare_global.body {
            let StatementKind::Interface(interface) = &inner.kind else {
                continue;
            };
            for member in &interface.members {
                match &member.kind {
                    InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) => {
                        if let Some(name) = member_name(&method.name) {
                            names.push(name);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    names
}

fn function_parameter_type_name(function: &FunctionDeclaration) -> Option<&str> {
    let parameter = function.parameters.first()?;
    let type_node = parameter.type_node.as_ref()?;
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
        _ => None,
    }
}

fn project(files: &[(&str, &str)]) -> BTreeMap<PathBuf, SourceFile> {
    files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), parse_file(source)))
        .collect()
}

#[test]
fn single_file_prunes_unused_declarations_and_keeps_side_effects() {
    let source = r#"
function deadFunction(): Int { return 1 }
class DeadClass {
  dead(): void {}
}
enum DeadEnum { A, B }
const deadConst = 1
let deadLet = 2
const sideEffect = Console.info("side")
declare global {
  interface Int {
    deadExtension(): Int { return 1 }
  }
}
function live(): Int { return 1 }
const liveValue = live()
Console.info(liveValue)
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );

    assert!(!top_function_names(&shaken)
        .iter()
        .any(|name| name == "deadFunction"));
    assert!(!top_class_names(&shaken)
        .iter()
        .any(|name| name == "DeadClass"));
    assert!(!top_enum_names(&shaken)
        .iter()
        .any(|name| name == "DeadEnum"));
    let variables = top_variable_names(&shaken);
    assert!(!variables.iter().any(|name| name == "deadConst"));
    assert!(!variables.iter().any(|name| name == "deadLet"));
    assert!(variables.iter().any(|name| name == "sideEffect"));
    assert!(variables.iter().any(|name| name == "liveValue"));
    assert!(declare_global_interface_methods(&shaken).is_empty());
    assert!(top_function_names(&shaken)
        .iter()
        .any(|name| name == "live"));
}

#[test]
fn entry_side_effects_only_prunes_unused_exports_but_keeps_call_chain() {
    let source = r#"
export function exportedUnused(): Int { return 1 }
export class ExportedClass {}
export function invoked(): Int {
  Console.info(helper())
  return 1
}
function helper(): Int { return 1 }
invoked()
export function alsoUnused(): Int { return 2 }
"#;
    let shaken = tree_shake_file(&parse_file(source), TreeShakeRoots::EntrySideEffectsOnly);
    let functions = top_function_names(&shaken);

    assert!(functions.iter().any(|name| name == "invoked"));
    assert!(functions.iter().any(|name| name == "helper"));
    assert!(!functions.iter().any(|name| name == "exportedUnused"));
    assert!(!functions.iter().any(|name| name == "alsoUnused"));
    assert!(!top_class_names(&shaken)
        .iter()
        .any(|name| name == "ExportedClass"));
}

#[test]
fn entry_exports_and_side_effects_keeps_exports_and_transitive_dependencies() {
    let source = r#"
export function exported(): Int { return helper() }
function helper(): Int { return 1 }
export class PublicClass {}
class PrivateDead {}
function privateDead(): Int { return 0 }
export const constant = 1
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let exports = top_level_export_names(&shaken);

    assert!(exports.iter().any(|name| name == "exported"));
    assert!(exports.iter().any(|name| name == "PublicClass"));
    assert!(exports.iter().any(|name| name == "constant"));
    assert!(top_function_names(&shaken)
        .iter()
        .any(|name| name == "helper"));
    assert!(!top_function_names(&shaken)
        .iter()
        .any(|name| name == "privateDead"));
    assert!(!top_class_names(&shaken)
        .iter()
        .any(|name| name == "PrivateDead"));
}

#[test]
fn cross_module_pure_dead_module_is_removed_and_dead_import_is_cleaned() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import { dead } from "./dead"
Console.info("main")
"#,
        ),
        (
            "dead.tsp",
            r#"
export function dead(): Int { return 1 }
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );

    assert!(shaken.contains_key(&PathBuf::from("main.tsp")));
    assert!(!shaken.contains_key(&PathBuf::from("dead.tsp")));
    assert!(!has_imports(&shaken[&PathBuf::from("main.tsp")]));
}

#[test]
fn cross_module_partial_import_keeps_only_referenced_export() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import { used } from "./lib"
Console.info(used())
"#,
        ),
        (
            "lib.tsp",
            r#"
export function used(): Int { return 1 }
export function unused(): Int { return 2 }
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let lib = shaken
        .get(&PathBuf::from("lib.tsp"))
        .expect("referenced module must remain");

    assert!(top_function_names(lib).iter().any(|name| name == "used"));
    assert!(!top_function_names(lib).iter().any(|name| name == "unused"));
    let main = &shaken[&PathBuf::from("main.tsp")];
    let imports = import_statements(main);
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0].source.value, "./lib");
    assert_eq!(imports[0].named_imports.len(), 1);
    assert_eq!(
        match &imports[0].named_imports[0].imported {
            ModuleExportName::Identifier(identifier) => identifier.name.as_str(),
            ModuleExportName::String(string) => string.value.as_str(),
        },
        "used"
    );
}

#[test]
fn side_effect_import_keeps_initialization_but_prunes_unused_exports() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import "./init"
export function entry(): void {}
"#,
        ),
        (
            "init.tsp",
            r#"
export function unused(): Int { return 1 }
Console.info("init")
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let init = shaken
        .get(&PathBuf::from("init.tsp"))
        .expect("side-effect module must remain");
    assert!(!top_function_names(init).iter().any(|name| name == "unused"));
    assert!(init
        .statements
        .iter()
        .any(|statement| matches!(statement.kind, StatementKind::Expression(_))));

    let main = &shaken[&PathBuf::from("main.tsp")];
    let imports = import_statements(main);
    assert_eq!(imports.len(), 1);
    assert_eq!(imports[0].source.value, "./init");
    assert!(imports[0].default_import.is_none());
    assert!(imports[0].namespace_import.is_none());
    assert!(imports[0].named_imports.is_empty());
}

#[test]
fn dynamic_import_keeps_target_module_exports() {
    let modules = project(&[
        ("main.tsp", "import(\"./lazy\")\n"),
        (
            "lazy.tsp",
            r#"
export function lazy(): Int { return 1 }
export class LazyClass {}
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntrySideEffectsOnly,
    );
    let lazy = shaken
        .get(&PathBuf::from("lazy.tsp"))
        .expect("dynamically imported module must remain");

    assert!(top_function_names(lazy).iter().any(|name| name == "lazy"));
    assert!(top_class_names(lazy).iter().any(|name| name == "LazyClass"));
}

#[test]
fn trap_prone_expressions_are_conservatively_retained() {
    let source = r#"
const items = [1, 2, 3]
const first = items[0]
let value: unknown = 1
const casted = value as Int
const safeRead = [1, 2, 3][0]
const big = 1 / 0
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let variables = top_variable_names(&shaken);

    assert!(variables.iter().any(|name| name == "first"));
    assert!(variables.iter().any(|name| name == "casted"));
    assert!(variables.iter().any(|name| name == "big"));
    assert!(!variables.iter().any(|name| name == "safeRead"));
}

#[test]
fn protocol_methods_are_kept_and_dead_class_methods_are_pruned() {
    let source = r#"
class Value {
  add(other: Value): Value { return this }
  equals(other: Value): Boolean { return true }
  iterator(): Int { return 1 }
  dispose(): void {}
  hashCode(): Int { return 1 }
  private deadPrivate(): void {}
  static deadStatic(): void {}
  deadMethod(): void {}
}
const value = new Value()
Console.info(value.add(value))
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let class = find_class(&shaken, "Value").expect("reachable class must remain");
    let members = class_member_names(class);

    for kept in ["add", "equals", "iterator", "dispose", "hashCode"] {
        assert!(
            members.iter().any(|name| name == kept),
            "missing protocol method {kept}"
        );
    }
    for dead in ["deadPrivate", "deadStatic", "deadMethod"] {
        assert!(
            !members.iter().any(|name| name == dead),
            "dead method {dead} should be pruned"
        );
    }
}

#[test]
fn static_overload_pruning_keeps_only_matching_overload() {
    let source = r#"
function pick(value: Int): Int { return 1 }
function pick(value: String): String { return "x" }
Console.info(pick(1))
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let overloads = top_function_overloads(&shaken, "pick");

    assert_eq!(overloads.len(), 1);
    assert_eq!(function_parameter_type_name(overloads[0]), Some("Int"));
}

#[test]
fn overload_used_as_value_is_conservatively_retained_in_full() {
    let source = r#"
function pick(value: Int): Int { return 1 }
function pick(value: String): String { return "x" }
const callback = pick
Console.info(callback)
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let overloads = top_function_overloads(&shaken, "pick");

    assert_eq!(overloads.len(), 2);
}

#[test]
fn declare_global_keeps_used_extension_and_prunes_unused_extension() {
    let source = r#"
declare global {
  interface Int {
    usedExtension(): Int { return 1 }
    unusedExtension(): Int { return 2 }
  }
}
const value: Int = (1).usedExtension()
Console.info(value)
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let methods = declare_global_interface_methods(&shaken);

    assert!(methods.iter().any(|name| name == "usedExtension"));
    assert!(!methods.iter().any(|name| name == "unusedExtension"));
}

#[test]
fn import_type_and_compile_time_modules_do_not_keep_runtime_modules() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import type { Marker } from "./types"
import { anything } from "std/ast"
Console.info("main")
"#,
        ),
        (
            "types.tsp",
            r#"
export interface Marker {}
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );

    assert!(!shaken.contains_key(&PathBuf::from("types.tsp")));
    assert!(!has_imports(&shaken[&PathBuf::from("main.tsp")]));
}

#[test]
fn compile_time_function_calls_are_treated_as_pure() {
    let source = r#"
@Evaluation(EvaluationTarget.CompileTime)
function probe(): Int { return 1 }
const unusedResult = probe()
const trapResult = 1 / 0
"#;
    let shaken = tree_shake_file(
        &parse_syntax_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let variables = top_variable_names(&shaken);

    assert!(!variables.iter().any(|name| name == "unusedResult"));
    assert!(variables.iter().any(|name| name == "trapResult"));
}

#[test]
fn namespace_import_keeps_only_used_members() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import * as lib from "./lib"
Console.info(lib.used())
"#,
        ),
        (
            "lib.tsp",
            r#"
export function used(): Int { return 1 }
export function unused(): Int { return 2 }
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let lib = shaken
        .get(&PathBuf::from("lib.tsp"))
        .expect("namespace-imported module must remain");

    assert!(top_function_names(lib).iter().any(|name| name == "used"));
    assert!(!top_function_names(lib).iter().any(|name| name == "unused"));
}

#[test]
fn reexported_symbols_are_tracked_across_modules() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import { forwarded } from "./barrel"
Console.info(forwarded())
"#,
        ),
        (
            "barrel.tsp",
            r#"
export { forwarded } from "./impl"
export function notForwarded(): Int { return 2 }
"#,
        ),
        (
            "impl.tsp",
            r#"
export function forwarded(): Int { return 1 }
export function unusedImpl(): Int { return 2 }
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let impl_file = shaken
        .get(&PathBuf::from("impl.tsp"))
        .expect("re-exported module must remain");

    assert!(top_function_names(impl_file)
        .iter()
        .any(|name| name == "forwarded"));
    assert!(!top_function_names(impl_file)
        .iter()
        .any(|name| name == "unusedImpl"));

    let barrel = shaken
        .get(&PathBuf::from("barrel.tsp"))
        .expect("barrel module must remain");
    assert!(!top_function_names(barrel)
        .iter()
        .any(|name| name == "notForwarded"));
}

#[test]
fn star_reexport_keeps_target_exports() {
    let modules = project(&[
        (
            "main.tsp",
            r#"
import { star } from "./barrel"
Console.info(star())
"#,
        ),
        (
            "barrel.tsp",
            r#"
export * from "./impl"
"#,
        ),
        (
            "impl.tsp",
            r#"
export function star(): Int { return 1 }
export function unusedImpl(): Int { return 2 }
"#,
        ),
    ]);

    let shaken = tree_shake_project(
        Path::new("main.tsp"),
        &modules,
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let impl_file = shaken
        .get(&PathBuf::from("impl.tsp"))
        .expect("star re-export target must remain");

    assert!(top_function_names(impl_file)
        .iter()
        .any(|name| name == "star"));
    assert!(!top_function_names(impl_file)
        .iter()
        .any(|name| name == "unusedImpl"));
}

#[test]
fn namespace_members_are_pruned_when_unused() {
    let source = r#"
namespace Util {
  export function used(): Int { return 1 }
  export function unused(): Int { return 2 }
}
Console.info(Util.used())
"#;
    let shaken = tree_shake_file(
        &parse_file(source),
        TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let namespace = shaken
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Namespace(namespace) => Some(namespace),
            _ => None,
        })
        .expect("reachable namespace must remain");
    let names = namespace
        .body
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) => match &inner.kind {
                    StatementKind::Function(function) => Some(function.name.name.clone()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();

    assert!(names.iter().any(|name| name == "used"));
    assert!(!names.iter().any(|name| name == "unused"));
}
