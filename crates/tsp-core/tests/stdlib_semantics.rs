use tsp::resolve_source;
use tsp::stdlib::{self, StdEnumMemberKind, StdEnumMemberValue, StdExportKind};

fn diagnostics(source: &str) -> Vec<String> {
    resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn assert_message(messages: &[String], expected: &str) {
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected a diagnostic containing {expected:?}, got {messages:?}"
    );
}

fn enum_member(specifier: &str, enum_name: &str, member_name: &str) -> stdlib::StdEnumMember {
    stdlib::enum_member(specifier, enum_name, member_name).unwrap_or_else(|| {
        panic!("expected `{specifier}` enum `{enum_name}` to have member `{member_name}`")
    })
}

fn enum_member_names(specifier: &str, enum_name: &str) -> Vec<&'static str> {
    stdlib::enum_members(specifier, enum_name)
        .unwrap_or_else(|| panic!("expected `{specifier}` to export enum `{enum_name}`"))
        .iter()
        .map(|member| member.name)
        .collect()
}

fn assert_constant_number_members(specifier: &str, enum_name: &str, expected: &[(&str, i64)]) {
    assert_eq!(
        enum_member_names(specifier, enum_name),
        expected.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    for &(name, value) in expected {
        let member = enum_member(specifier, enum_name, name);
        assert_eq!(member.kind, StdEnumMemberKind::Constant);
        assert_eq!(
            member.value,
            Some(StdEnumMemberValue::Number(value)),
            "unexpected value for `{enum_name}.{name}`"
        );
        assert!(member.type_name.is_none());
        assert!(member.fields.is_empty());
    }
}

fn assert_constant_string_members(
    specifier: &str,
    enum_name: &str,
    expected: &[(&'static str, &'static str)],
) {
    assert_eq!(
        enum_member_names(specifier, enum_name),
        expected.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    for &(name, value) in expected {
        let member = enum_member(specifier, enum_name, name);
        assert_eq!(member.kind, StdEnumMemberKind::Constant);
        assert_eq!(
            member.value,
            Some(StdEnumMemberValue::String(value)),
            "unexpected value for `{enum_name}.{name}`"
        );
        assert!(member.type_name.is_none());
        assert!(member.fields.is_empty());
    }
}

#[test]
fn invalid_std_imports_do_not_leave_bindings() {
    for (source, import_error, binding_error) in [
        (
            "import type { Addition } from \"std\"\ntype Add = Addition",
            "does not export `Addition`",
            "cannot find type name `Addition`",
        ),
        (
            "import { Ordering } from \"std\"\nconst less = Ordering.Less",
            "does not export `Ordering`",
            "cannot find name `Ordering`",
        ),
        (
            "import { Missing } from \"std\"\nMissing()",
            "does not export `Missing`",
            "cannot find name `Missing`",
        ),
        (
            "import Missing from \"std\"\nMissing()",
            "has no default export",
            "cannot find name `Missing`",
        ),
        (
            "import type { setTimeout } from \"std/async\"\ntype Timer = setTimeout",
            "value-only export",
            "cannot find type name `setTimeout`",
        ),
        (
            "import { TypeNode } from \"std/ast\"\ntype Node = TypeNode",
            "type-only export",
            "cannot find type name `TypeNode`",
        ),
        (
            "import { Thing } from \"std/core\"\nThing()",
            "unknown standard module `std/core`",
            "cannot find name `Thing`",
        ),
    ] {
        let messages = diagnostics(source);
        assert_message(&messages, import_error);
        assert_message(&messages, binding_error);
    }
}

#[test]
fn std_namespace_supports_value_and_type_access() {
    resolve_ok(
        r#"
import * as Std from "std"
import * as Async from "std/async"
import * as Ast from "std/ast"
import * as Operators from "std/operator"

let count: Std.Number = Std.Number("1")
let pending: Async.Promise<Std.Number> = Async.Promise.resolve(1)
let node: Ast.TypeNode
let declaration: Ast.ImportDeclaration
let reference: Ast.TypeReference
const identifier = Ast.createIdentifier("example")
const error = new Std.Error("boom")
const ordering: Operators.Ordering = Operators.Ordering.Less
const target: Std.AnnotationTarget = Std.AnnotationTarget.ClassDeclaration
"#,
    );

    resolve_ok(
        r#"
import type * as Std from "std"

type Count = Std.Number
type Pair = Std.Union<Number, String>
"#,
    );
}

#[test]
fn std_namespace_rejects_unknown_and_misclassified_members() {
    let messages = diagnostics(
        r#"
import * as Std from "std"
import * as Async from "std/async"
import * as Ast from "std/ast"

const missing = Std.Missing
const typeAsValue = Ast.TypeNode
type MissingType = Std.Missing
type ValueAsType = Async.setTimeout
type NumberArity = Std.Number<String>
type UnionArity = Std.Union<Number>
new Std.Number("1")
"#,
    );

    assert_message(&messages, "does not export `Missing`");
    assert_message(
        &messages,
        "`TypeNode` is a type-only export of `std/ast` and cannot be used as a value",
    );
    assert_message(
        &messages,
        "`setTimeout` is a value-only export of `std/async` and cannot be used as a type",
    );
    assert_message(&messages, "type `Std.Number` expects 0 type argument");
    assert_message(&messages, "type `Std.Union` expects 2 type argument");
    assert_message(
        &messages,
        "value `Std.Number` does not have a construct signature",
    );
}

#[test]
fn std_namespace_is_read_only() {
    let messages = diagnostics(
        r#"
import * as Std from "std"

Std = Std
Std.Number = Number
Std["String"] = String
"#,
    );

    assert_message(&messages, "cannot assign to `Std`");
    assert!(
        messages
            .iter()
            .filter(|message| message.contains("cannot assign to a member"))
            .count()
            >= 2,
        "expected both namespace member assignments to fail, got {messages:?}"
    );
}

#[test]
fn namespace_import_from_unknown_std_module_has_no_binding() {
    let messages = diagnostics(
        r#"
import * as Bad from "std/nope"
Bad.Thing
"#,
    );

    assert_message(&messages, "unknown standard module `std/nope`");
    assert_message(&messages, "cannot find name `Bad`");
}

#[test]
fn validates_std_reexports_with_sources() {
    resolve_ok(
        r#"
export { Number } from "std"
export { TypeNode } from "std/ast"
export type { Number as Numeric } from "std"
export type { TypeNode as NodeType } from "std/ast"
export * from "std/collections"
export * as Async from "std/async"
export type * from "std/binary"
export type * as Binary from "std/binary"
"#,
    );

    let messages = diagnostics(
        r#"
export { Missing } from "std"
export type { setTimeout } from "std/async"
export * from "std/core"
export * as Nope from "std/core"
export { Thing } from "std/core"
"#,
    );

    assert_message(&messages, "does not export `Missing`");
    assert_message(
        &messages,
        "`setTimeout` is a value-only export of `std/async` and cannot be re-exported with `type`",
    );
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.contains("unknown standard module `std/core`"))
            .count(),
        3,
        "expected one module diagnostic per re-export, got {messages:?}"
    );
}

#[test]
fn reexports_do_not_create_local_bindings() {
    let messages = diagnostics(
        r#"
export { Array } from "std/collections"
type LocalArray = Array
"#,
    );

    assert_message(&messages, "cannot find type name `Array`");
}

#[test]
fn standard_library_table_matches_confirmed_exports() {
    for (specifier, name, type_arguments) in [
        ("std", "Union", (2, 2)),
        ("std/operator", "Ordering", (0, 0)),
        ("std", "AnnotationTarget", (0, 0)),
        ("std", "EvaluationTarget", (0, 0)),
        ("std", "PlatformTarget", (0, 0)),
        ("std", "ArchitectureTarget", (0, 0)),
        ("std", "Optional", (1, 1)),
        ("std", "Nullable", (1, 1)),
        ("std", "Nullish", (1, 1)),
        ("std/async", "Awaitable", (1, 2)),
        ("std/collections", "IteratorResult", (1, 2)),
    ] {
        let export = stdlib::export(specifier, name).expect("enum export exists");
        assert_eq!(export.kind, StdExportKind::TypeAndValue);
        assert!(export.has_value());
        assert!(export.has_type());
        assert_eq!(export.type_arguments, Some(type_arguments));
        assert!(export
            .enum_members
            .is_some_and(|members| !members.is_empty()));
        assert_eq!(stdlib::export_has_value(specifier, name), Some(true));
        assert_eq!(stdlib::export_has_type(specifier, name), Some(true));
    }

    for name in ["ImportDeclaration", "TypeReference"] {
        let export = stdlib::export("std/ast", name).expect("AST type export exists");
        assert_eq!(export.kind, StdExportKind::Type);
        assert_eq!(export.type_arguments, Some((0, 0)));
    }

    for name in ["Transparent", "Evaluation", "Platform", "Architecture"] {
        let export = stdlib::export("std", name).expect("builtin macro export exists");
        assert_eq!(export.kind, StdExportKind::BuiltinMacro);
        assert!(export.has_value());
        assert!(!export.has_type());
        assert!(!export.constructible);
        assert!(stdlib::export("std/ast", name).is_none());
    }

    assert!(stdlib::export("std/collections", "WeakMap").is_none());
    assert!(stdlib::export("std/collections", "WeakSet").is_none());
    let retention = stdlib::export("std", "RetentionPolicy").expect("RetentionPolicy export");
    assert!(retention.has_type() && retention.has_value());
    assert_eq!(
        stdlib::enum_members("std", "RetentionPolicy")
            .expect("RetentionPolicy members")
            .iter()
            .map(|member| member.name)
            .collect::<Vec<_>>(),
        vec!["Source", "Binary", "Runtime"]
    );
    let annotation_retention =
        stdlib::export("std", "AnnotationRetention").expect("AnnotationRetention alias");
    assert_eq!(annotation_retention.kind, StdExportKind::TypeAndValue);
    assert_eq!(annotation_retention.identity, retention.identity);
    assert_eq!(
        stdlib::enum_members("std", "AnnotationRetention")
            .expect("AnnotationRetention members")
            .iter()
            .map(|member| member.name)
            .collect::<Vec<_>>(),
        vec!["Source", "Binary", "Runtime"]
    );
    for name in ["Number", "String", "Boolean"] {
        let export = stdlib::export("std", name).expect("primitive export exists");
        assert_eq!(export.kind, StdExportKind::TypeAndValue);
        assert_eq!(export.type_arguments, Some((0, 0)));
        assert!(export.has_type());
        assert!(export.has_value());
    }

    assert_eq!(stdlib::export_has_value("std", "Optional"), Some(true));
    assert_eq!(stdlib::export_has_type("std", "Optional"), Some(true));
    assert_eq!(
        stdlib::export_has_value("std/async", "setTimeout"),
        Some(true)
    );
    assert_eq!(
        stdlib::export_has_type("std/async", "setTimeout"),
        Some(false)
    );
    assert_eq!(stdlib::export_has_value("std", "Missing"), None);
    assert_eq!(stdlib::export_has_type("std", "Missing"), None);
    for (name, expected) in [
        ("Optional", vec![("T", "T"), ("Undefined", "undefined")]),
        ("Nullable", vec![("T", "T"), ("Null", "null")]),
        (
            "Nullish",
            vec![("T", "T"), ("Null", "null"), ("Undefined", "undefined")],
        ),
    ] {
        let export = stdlib::export("std", name).expect("transparent enum export");
        assert_eq!(export.kind, StdExportKind::TypeAndValue);
        assert_eq!(export.type_parameter_names, &["T"]);
        let members = stdlib::enum_members("std", name).expect("transparent enum members");
        assert_eq!(
            members
                .iter()
                .map(|member| (member.name, member.type_name.unwrap_or_default()))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(members
            .iter()
            .all(|member| member.kind == StdEnumMemberKind::Transparent
                && member.value.is_none()
                && member.fields.is_empty()));
    }
}

#[test]
fn std_ast_and_async_exports_match_v0_1_59_identities() {
    for name in [
        "Node",
        "Declaration",
        "Expression",
        "Statement",
        "TypeNode",
        "Pattern",
        "SourceFile",
        "Diagnostic",
        "SyntaxKind",
        "Type",
        "Identifier",
        "Literal",
        "Annotation",
        "ClassDeclaration",
        "FunctionDeclaration",
        "MethodDeclaration",
        "InterfaceDeclaration",
        "EnumDeclaration",
        "TypeAliasDeclaration",
        "NamespaceDeclaration",
        "AnnotationDeclaration",
        "MacroDeclaration",
        "ImportDeclaration",
        "ExportDeclaration",
        "TypeReference",
        "CallExpression",
        "ArrowFunctionExpression",
        "ReturnStatement",
        "BlockStatement",
        "TypeChecker",
        "MacroContext",
    ] {
        let export = stdlib::export("std/ast", name).expect("AST type export exists");
        assert_eq!(export.kind, StdExportKind::Type);
        assert_eq!(export.type_arguments, Some((0, 0)));
        assert!(export.has_type());
        assert!(!export.has_value());
        assert!(!export.constructible);
    }

    for name in [
        "createIdentifier",
        "createClassDeclaration",
        "createFunctionDeclaration",
        "useMacroContext",
    ] {
        let export = stdlib::export("std/ast", name).expect("AST value export exists");
        assert_eq!(export.kind, StdExportKind::Value);
        assert_eq!(export.type_arguments, Some((0, 0)));
        assert!(!export.has_type());
        assert!(export.has_value());
        assert!(!export.constructible);
    }

    for name in ["Transparent", "Evaluation", "Platform", "Architecture"] {
        let export = stdlib::export("std", name).expect("builtin macro export exists");
        assert_eq!(export.kind, StdExportKind::BuiltinMacro);
        assert_eq!(export.type_arguments, None);
        assert!(!export.has_type());
        assert!(export.has_value());
        assert!(!export.constructible);
        assert!(export.identity.starts_with("std:BuiltinMacro."));
    }

    for name in ["Awaited", "AwaitedError"] {
        let export = stdlib::export("std/async", name).expect("async type export exists");
        assert_eq!(export.kind, StdExportKind::Type);
        assert_eq!(export.type_arguments, Some((1, 1)));
        assert!(export.has_type());
        assert!(!export.has_value());
    }
}

#[test]
fn std_enum_member_tables_match_v0_1_57_declarations() {
    assert_constant_number_members(
        "std/operator",
        "Ordering",
        &[("Less", 0), ("Equal", 1), ("Greater", 2), ("Unordered", 3)],
    );
    assert_constant_number_members(
        "std",
        "AnnotationTarget",
        &[
            ("ClassDeclaration", 0),
            ("ClassMethodDeclaration", 1),
            ("ClassMethodParameterDeclaration", 2),
            ("ClassGetterDeclaration", 3),
            ("ClassSetterDeclaration", 4),
            ("ClassFieldDeclaration", 5),
            ("InterfaceDeclaration", 6),
            ("InterfaceMethodDeclaration", 7),
            ("InterfaceMethodParameterDeclaration", 8),
            ("InterfaceGetterDeclaration", 9),
            ("InterfaceSetterDeclaration", 10),
            ("InterfaceFieldDeclaration", 11),
            ("EnumDeclaration", 12),
            ("FunctionDeclaration", 13),
            ("FunctionParameterDeclaration", 14),
        ],
    );
    assert_constant_string_members(
        "std",
        "EvaluationTarget",
        &[("CompileTime", "compile-time"), ("Runtime", "runtime")],
    );
    assert_constant_string_members(
        "std",
        "PlatformTarget",
        &[
            ("Windows", "windows"),
            ("MacOS", "macos"),
            ("Linux", "linux"),
            ("Android", "android"),
            ("IOS", "ios"),
            ("HarmonyOS", "harmonyos"),
            ("OpenHarmony", "openharmony"),
            ("FreeBSD", "freebsd"),
        ],
    );
    assert_constant_string_members(
        "std",
        "ArchitectureTarget",
        &[
            ("X64", "x64"),
            ("ARM64", "arm64"),
            ("X86", "x86"),
            ("ARM", "arm"),
            ("RISCV64", "riscv64"),
            ("WASM32", "wasm32"),
            ("WASM64", "wasm64"),
        ],
    );

    for (name, type_name) in [("T", "T"), ("Promise", "Promise<T, E>")] {
        let member = enum_member("std/async", "Awaitable", name);
        assert_eq!(member.kind, StdEnumMemberKind::Transparent);
        assert_eq!(member.value, None);
        assert_eq!(member.type_name, Some(type_name));
        assert!(member.fields.is_empty());
    }
    for (name, type_name) in [("A", "A"), ("B", "B")] {
        let member = enum_member("std", "Union", name);
        assert_eq!(member.kind, StdEnumMemberKind::Transparent);
        assert_eq!(member.value, None);
        assert_eq!(member.type_name, Some(type_name));
        assert!(member.fields.is_empty());
    }
    for (name, field_type) in [("Yield", "T"), ("Done", "R")] {
        let member = enum_member("std/collections", "IteratorResult", name);
        assert_eq!(member.kind, StdEnumMemberKind::Tagged);
        assert_eq!(member.value, None);
        assert!(member.type_name.is_none());
        assert_eq!(
            member
                .fields
                .iter()
                .map(|field| (field.name, field.type_name))
                .collect::<Vec<_>>(),
            vec![("value", field_type)]
        );
    }
}

#[test]
fn ordering_ascending_is_not_a_standard_enum_member() {
    assert!(stdlib::has_enum_member("std/operator", "Ordering", "Less"));
    assert!(!stdlib::has_enum_member(
        "std/operator",
        "Ordering",
        "Ascending"
    ));
    assert!(stdlib::enum_member("std/operator", "Ordering", "Ascending").is_none());
}

#[test]
fn std_enums_and_ast_macros_are_importable() {
    resolve_ok(
        r#"
import { Ordering } from "std/operator"
import { AnnotationTarget, EvaluationTarget, PlatformTarget, ArchitectureTarget } from "std"
import type { ImportDeclaration, TypeReference } from "std/ast"
import { Evaluation, Platform, Architecture } from "std"

const ordering: Ordering = Ordering.Less
const annotationTarget: AnnotationTarget = AnnotationTarget.ClassDeclaration
const evaluation: EvaluationTarget = EvaluationTarget.CompileTime
const platform: PlatformTarget = PlatformTarget.Windows
const architecture: ArchitectureTarget = ArchitectureTarget.X64
let importDeclaration: ImportDeclaration
let typeReference: TypeReference
"#,
    );

    let messages = diagnostics(
        r#"
import { Evaluation } from "std"
new Evaluation()
"#,
    );
    assert_message(&messages, "macro `Evaluation` can only be invoked with `@`");
}

#[test]
fn imported_ast_builtin_macros_are_usable_as_annotations() {
    resolve_ok(
        r#"
import { Transparent, Evaluation, Platform, Architecture } from "std"
import { EvaluationTarget, PlatformTarget, ArchitectureTarget } from "std"

@Transparent
interface Both<A, B> extends A, B {}

@Evaluation(EvaluationTarget.Runtime)
@Platform(PlatformTarget.Linux)
@Architecture(ArchitectureTarget.X64)
function selected(): Number {
  return 1
}
"#,
    );
}

#[test]
fn std_enums_use_their_declared_members_in_values_patterns_and_types() {
    resolve_ok(
        r#"
import { Ordering } from "std/operator"
import { IteratorResult } from "std/collections"
import * as Std from "std/operator"
import * as Collections from "std/collections"
import { IteratorResult as Result } from "std/collections"

const less: Ordering = Ordering.Less
const unordered: Std.Ordering = Std.Ordering.Unordered
const yielded: IteratorResult<Number> = IteratorResult.Yield(1)
const importedAlias: Result<Number> = Result.Done(undefined)

function classify(value: Std.Ordering): Number {
  return match (value) {
    Std.Ordering.Less => 0,
    Std.Ordering.Equal => 0,
    Std.Ordering.Greater => 0,
    Std.Ordering.Unordered => 0,
  }
}
"#,
    );

    let source = r#"
import { Ordering } from "std/operator"
import { IteratorResult } from "std/collections"
import * as Std from "std/operator"
import * as Collections from "std/collections"

const missing = Ordering.Ascending
const qualifiedMissing = Std.Ordering.Ascending
const missingPayload = IteratorResult.Yield()
const extraPayload = Collections.IteratorResult.Done(1, 2)

function classify(value: Std.Ordering): Number {
  return match (value) {
    Std.Ordering.Less => 0,
    Std.Ordering.Ascending => 1,
    Std.Ordering.Equal => 0,
    Std.Ordering.Greater => 0,
    Std.Ordering.Unordered => 0,
  }
}
"#;
    let errors = resolve_source(source).expect_err("unknown enum members and invalid payloads");
    for (start, member) in source.match_indices("Ascending") {
        assert!(
            errors.iter().any(|error| {
                error.code.as_deref() == Some("unknown-enum-member")
                    && error.span == tsp::Span::new(start, start + member.len())
                    && error
                        .message
                        .ends_with("Ordering` has no member `Ascending`")
            }),
            "missing Ordering member diagnostic at byte {start}: {errors:?}"
        );
    }
    let messages: Vec<_> = errors.into_iter().map(|error| error.message).collect();
    assert_message(
        &messages,
        "enum member `IteratorResult.Yield` expects 1 payload value(s), but 0 were provided",
    );
    assert_message(
        &messages,
        "enum member `IteratorResult.Done` expects 1 payload value(s), but 2 were provided",
    );
}

#[test]
fn std_enum_types_participate_in_match_exhaustiveness() {
    let errors = resolve_source(
        r#"
import * as Std from "std/operator"

function classify(value: Std.Ordering): Number {
  return match (value) {
    Std.Ordering.Less => 0,
    Std.Ordering.Equal => 0,
    Std.Ordering.Greater => 0,
  }
}
"#,
    )
    .expect_err("the match omits Ordering.Unordered");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code.as_deref(), Some("non-exhaustive-match"));
    assert!(
        errors[0].message.ends_with("Ordering.Unordered`"),
        "{errors:?}"
    );
}

#[test]
fn imported_std_types_keep_their_arity() {
    let messages = diagnostics(
        r#"
import { Number as N, String as S } from "std"
import { Ordering } from "std/operator"
import type { Union } from "std"
import { Array as CollectionArray } from "std/collections"

type NumberWithoutArguments = N
type BadNumber = N<String>
type BadString = S<Number, String>
type BadUnion = Union<Number>
type BadOrdering = Ordering<String>
type BadArray = CollectionArray
"#,
    );

    assert_message(&messages, "type `N` expects 0 type argument");
    assert_message(&messages, "type `S` expects 0 type argument");
    assert_message(&messages, "type `Union` expects 2 type argument");
    assert_message(&messages, "type `Ordering` expects 0 type argument");
    assert_message(&messages, "type `CollectionArray` expects 1 type argument");
}
