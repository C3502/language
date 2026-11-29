use tsp::ast::{InterfaceMemberKind, SourceFile, StatementKind};
use tsp::{parse, parse_syntax, validate_source, Span};

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected parsing to pass: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

fn validation_diagnostics(source: &str) -> Vec<tsp::Diagnostic> {
    let source_file = parse_syntax(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected syntax parsing to pass: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    validate_source(&source_file)
}

fn span_of(source: &str, text: &str) -> Span {
    let start = source
        .find(text)
        .unwrap_or_else(|| panic!("expected source to contain {text:?}"));
    Span::new(start, start + text.len())
}

fn span_of_last(source: &str, text: &str) -> Span {
    let start = source
        .rfind(text)
        .unwrap_or_else(|| panic!("expected source to contain {text:?}"));
    Span::new(start, start + text.len())
}

fn assert_validation_code_at(source: &str, code: &str, span: Span) {
    let diagnostics = validation_diagnostics(source);
    let matching = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some(code))
        .collect::<Vec<_>>();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly one `{code}` diagnostic, got {diagnostics:?}"
    );
    assert_eq!(
        matching[0].span, span,
        "unexpected span for `{code}` diagnostic: {diagnostics:?}"
    );
}

#[test]
fn parses_generic_call_signature_after_previous_member_return_type() {
    let source = r#"interface Callable {
  (value: Number): String
  <T>(value: T): T
}"#;
    let source_file = parse_ok(source);
    let StatementKind::Interface(interface) = &source_file.statements[0].kind else {
        panic!("expected an interface declaration");
    };

    assert_eq!(interface.members.len(), 2);
    assert!(matches!(
        interface.members[0].kind,
        InterfaceMemberKind::CallSignature(_)
    ));
    assert!(matches!(
        interface.members[1].kind,
        InterfaceMemberKind::CallSignature(_)
    ));
    assert_eq!(
        interface.members[0].span,
        span_of(source, "(value: Number): String")
    );
    assert_eq!(
        interface.members[1].span,
        span_of(source, "<T>(value: T): T")
    );
}

#[test]
fn rejects_alpha_equivalent_generic_function_overloads() {
    let source = r#"function convert<T>(value: T): T {
  return value
}

function convert<U>(item: U): U {
  return item
}"#;

    assert_validation_code_at(
        source,
        "duplicate-overload",
        span_of_last(source, "convert"),
    );
}

#[test]
fn requires_an_independent_body_for_each_function_overload() {
    let source = r#"function convert(value: Number): String
function convert(value: String): Number"#;
    let diagnostics = parse_syntax(source).expect_err("expected a missing implementation body");

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, None);
    assert_eq!(diagnostics[0].message, "expected `{`, found `function`");
    assert_eq!(diagnostics[0].span, span_of_last(source, "function"));
}

#[test]
fn rejects_alpha_equivalent_generic_constructor_overloads() {
    let source = r#"class Box {
  constructor<T>(value: T) {}
  constructor<U>(item: U) {}
}"#;

    assert_validation_code_at(
        source,
        "duplicate-overload",
        span_of(source, "constructor<U>(item: U) {}"),
    );
}

#[test]
fn rejects_alpha_equivalent_interface_signatures() {
    let method_source = r#"interface Service {
  convert<T>(value: T): T
  convert<U>(item: U): U
}"#;
    assert_validation_code_at(
        method_source,
        "duplicate-overload",
        span_of_last(method_source, "convert"),
    );

    let call_source = r#"interface Callable {
  (value: Number): String
  (item: (Number)): Boolean
}"#;
    assert_validation_code_at(
        call_source,
        "duplicate-overload",
        span_of(call_source, "(item: (Number)): Boolean"),
    );

    let construct_source = r#"class Value {}

interface Constructable {
  new (value: Number): Value
  new (item: (Number)): Value
}"#;
    assert_validation_code_at(
        construct_source,
        "duplicate-overload",
        span_of(construct_source, "new (item: (Number)): Value"),
    );
}

#[test]
fn rejects_index_signatures_in_constructor_signature_interfaces() {
    let source = r#"class Value {}

interface Constructable {
  new (value: Number): Value
  [key: String]: unknown
}"#;

    assert_validation_code_at(
        source,
        "construct-signature-member",
        span_of(source, "[key: String]: unknown"),
    );
}

#[test]
fn keeps_distinct_generic_signatures() {
    let source = r#"function constrained<T extends Number>(value: T): T {
  return value
}

function constrained<U extends String>(value: U): U {
  return value
}

function arity<T>(value: T): T {
  return value
}

function arity<T, U>(value: T): T {
  return value
}"#;
    let diagnostics = validation_diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("duplicate-overload")),
        "distinct generic signatures must not be treated as duplicates: {diagnostics:?}"
    );
}

#[test]
fn allows_conditional_implementations_with_equivalent_generic_signatures() {
    let source = r#"import { Platform } from "std/ast"
import { PlatformTarget } from "std"

@Platform(PlatformTarget.Windows)
function platformValue<T>(value: T): T {
  return value
}

@Platform(PlatformTarget.Linux)
function platformValue<U>(item: U): U {
  return item
}

function platformValue<V>(fallback: V): V {
  return fallback
}"#;
    let diagnostics = validation_diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code.as_deref() != Some("duplicate-overload")),
        "conditional implementations may share an equivalent generic signature: {diagnostics:?}"
    );
}

#[test]
fn local_platform_annotation_does_not_disable_duplicate_detection() {
    let source = r#"annotation Platform {
  constructor() {}
}

@Platform
function value<T>(input: T): T {
  return input
}

@Platform
function value<U>(input: U): U {
  return input
}"#;
    let diagnostics = validation_diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("duplicate-overload")),
        "a user annotation named Platform must not suppress duplicate detection: {diagnostics:?}"
    );
}

#[test]
fn rejects_statements_after_any_terminating_type_return() {
    let source = r#"interface After<T> {
  return T
  type Hidden = T
}"#;

    assert_validation_code_at(
        source,
        "unreachable-type-computation",
        span_of(source, "type Hidden = T"),
    );
}

#[test]
fn deduplicates_transparent_interface_constraints() {
    let source = r#"import { Transparent } from "std/ast"

@Transparent
interface Both<A, B> extends A, B {}

const both: Both<Number, Number> = 1
const number: Number = both"#;
    let diagnostics = tsp::check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "transparent duplicate constraints must normalize to Number: {diagnostics:?}"
    );
}
