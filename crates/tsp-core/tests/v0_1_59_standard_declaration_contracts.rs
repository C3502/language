use tsp::{check, CheckPhase};

fn diagnostics(source: &str) -> Vec<tsp::CheckDiagnostic> {
    check(source).diagnostics
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected `{expected}` for:\n{source}\ngot: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics for:\n{source}\ngot: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn core_class_declarations_are_checked() {
    assert_code(
        r#"
import { Error, RegExp } from "std"

const error: Error = new Error("x")
const wrongMessage: Number = error.message
const unknown: String = error.nonexistent
const regexp: RegExp = new RegExp("x")
const wrongSource: Number = regexp.source
new Error(1, 2, 3)
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import { RegExp } from "std"
const wrong: Number = RegExp.escape(1)
"#,
        "argument-type",
    );
}

#[test]
fn standard_protocol_interfaces_are_checked() {
    assert_code(
        r#"
import type { Disposable } from "std"
declare const resource: Disposable<void>
const wrong: Number = resource.dispose(1)
"#,
        "argument-count",
    );

    assert_code(
        r#"
import type { Hashable, Cloneable } from "std"
class Missing implements Hashable, Cloneable {}
"#,
        "implements-member-missing",
    );
}

#[test]
fn std_ast_declarations_are_checked() {
    assert_code(
        r#"
import type { MacroContext, TypeChecker } from "std/ast"

function inspect(checker: TypeChecker, context: MacroContext): void {
  checker.nonexistent()
  context.nonexistent()
}
"#,
        "member-not-found",
    );
}

#[test]
fn retention_compatibility_alias_shares_identity() {
    assert_ok(
        r#"
import { AnnotationRetention, RetentionPolicy } from "std"

const a: AnnotationRetention = RetentionPolicy.Source
const b: RetentionPolicy = AnnotationRetention.Source
"#,
    );
}

#[test]
fn prelude_static_members_reject_unknown_names() {
    assert_code(
        r#"
const a: Number = Number.nonexistent
const b: Number = String.nonexistent("x")
const c: Number = Object.nonexistent
"#,
        "member-not-found",
    );
}
