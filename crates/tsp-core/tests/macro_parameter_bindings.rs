use tsp::ast::StatementKind;
use tsp::{expand, parse};

fn expanded_classes(source: &str) -> Vec<String> {
    parse(source).expect("parameter patterns should parse");
    expand(source)
        .expect("parameter patterns should execute")
        .statements
        .into_iter()
        .filter_map(|statement| match statement.kind {
            StatementKind::Class(class) => Some(class.name.name),
            _ => None,
        })
        .collect()
}

#[test]
fn macro_binds_tuple_arguments_and_uses_the_whole_parameter_default() {
    let source = r#"
import { ClassDeclaration, createClassDeclaration } from "std/ast"
macro Rename(
  target: ClassDeclaration,
  [name, count]: [String, Number] = [target.name.name, 2],
  suffix: String = name + String(count)
): ClassDeclaration {
  return createClassDeclaration(suffix, [])
}
@Rename(["Given", 3])
class Explicit {}
@Rename
class Missing {}
@Rename(undefined)
class Undef {}
"#;
    assert_eq!(expanded_classes(source), ["Given3", "Missing2", "Undef2"]);
}

#[test]
fn helper_binds_nested_arrays_holes_defaults_and_rest_left_to_right() {
    let source = r#"
import { ClassDeclaration, createClassDeclaration } from "std/ast"
function label(
  seed: String,
  [first = seed, , [second = first] = [], ...tail]: unknown[] = [],
  suffix: String = second + String(tail.length)
): String {
  return first + suffix
}
macro Rename(target: ClassDeclaration): ClassDeclaration {
  const a = label("A")
  const b = label("B", undefined)
  const c = label("C", [undefined, "skip", ["D"], 3, 4])
  return createClassDeclaration(a + b + c, [])
}
@Rename
class Subject {}
"#;
    assert_eq!(expanded_classes(source), ["AA0BB0CD2"]);
}

#[test]
fn rest_parameter_destructuring_preserves_present_values_and_skips_their_defaults() {
    let source = r#"
import { ClassDeclaration, createClassDeclaration } from "std/ast"
function fail(): String { return "x"[1] }
function probe(...[first = fail(), , ...rest]: unknown[]): Boolean {
  return first === null && rest[0] === false && rest[1] === 0 && rest.length === 2
}
macro Rename(target: ClassDeclaration, [name = fail()]: String[] = [fail()]): ClassDeclaration {
  if (probe(null, "skip", false, 0)) { return createClassDeclaration(name, []) }
  return target
}
@Rename(["Verified"])
class Subject {}
"#;
    assert_eq!(expanded_classes(source), ["Verified"]);
}

#[test]
fn invalid_values_and_uninitialized_defaults_report_the_failing_source() {
    for (parameters, arguments, code, message, failing_source) in [
        (
            "[[inner]]",
            "[null]",
            "macro-argument-type",
            "got null",
            "[inner]",
        ),
        (
            "[item] = []",
            "null",
            "macro-argument-type",
            "got null",
            "[item]",
        ),
        (
            "[item]: Number[]",
            r#"["wrong"]"#,
            "macro-argument-type",
            "argument #1",
            "[item]: Number[]",
        ),
        (
            "[first = later(), later]",
            "[]",
            "macro-execution",
            "uninitialized",
            "later",
        ),
        (
            "[first = later()], later = 1",
            "[]",
            "macro-execution",
            "uninitialized",
            "later",
        ),
        (
            "[first = first]",
            "[]",
            "macro-execution",
            "uninitialized",
            "first",
        ),
        (
            "[item = \"x\"[1]]",
            "[]",
            "macro-execution",
            "out of bounds",
            "\"x\"[1]",
        ),
    ] {
        let source = format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
function later(): Number {{ return 1 }}
function probe({parameters}): void {{}}
macro Verify(target: ClassDeclaration): ClassDeclaration {{
  probe({arguments})
  return target
}}
@Verify
class Subject {{}}
"#
        );
        parse(&source).expect("parse diagnostic case");
        let diagnostics = expand(&source).expect_err(parameters);
        let [error] = diagnostics.as_slice() else {
            panic!("{diagnostics:#?}");
        };
        assert_eq!(error.code.as_deref(), Some(code), "{error:?}");
        assert!(error.message.contains(message), "{error:?}");
        assert_eq!(&source[error.span.start..error.span.end], failing_source);
    }
}
