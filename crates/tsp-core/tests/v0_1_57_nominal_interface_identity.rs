use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn requires_explicit_object_interface_implementation() {
    resolve_ok(
        r#"
interface Entity {
  id: Number
}

class User implements Entity {
  id: Number = 1
}

const entity: Entity = new User()
"#,
    );

    assert_code(
        r#"
interface Entity {
  id: Number
}

class User {
  id: Number = 1
}

const entity: Entity = new User()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Entity {
  id: Number
}

class User implements Entity {
  id: Number = 1
}

const erased: Object = new User()
const entity: Entity = erased
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn keeps_object_interfaces_and_classes_nominally_distinct() {
    assert_code(
        r#"
interface Left {
  value: Number
}

interface Right {
  value: Number
}

function consume(value: Left): void {}
function forward(value: Right): void {
  consume(value)
}
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Left {
  value: Number = 1
}

class Right {
  value: Number = 1
}

const left: Left = new Left()
const right: Right = left
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn accepts_matching_generic_interface_heritage_arguments() {
    resolve_ok(
        r#"
interface Box<T> {
  value: T
}

interface StringBox extends Box<String> {}

function consume(box: Box<String>): void {}
function forward(box: StringBox): void {
  consume(box)
}
"#,
    );
}

#[test]
fn rejects_mismatched_generic_interface_heritage_arguments() {
    assert_code(
        r#"
interface Box<T> {
  value: T
}

interface NumberBox extends Box<Number> {}

function consume(box: Box<String>): void {}
function forward(box: NumberBox): void {
  consume(box)
}
"#,
        "argument-type",
    );
}

#[test]
fn checks_generic_class_heritage_arguments() {
    assert_code(
        r#"
class Box<T> {}
class NumberBox extends Box<Number> {}

function consume(box: Box<String>): void {}
function forward(box: NumberBox): void {
  consume(box)
}
"#,
        "argument-type",
    );
}

#[test]
fn checks_generic_implementation_arguments() {
    resolve_ok(
        r#"
interface Box<T> {
  value: T
}

class StringBox implements Box<String> {
  value: String = ""
}

function consume(box: Box<String>): void {}
function forward(): void {
  consume(new StringBox())
}
"#,
    );

    assert_code(
        r#"
interface Box<T> {
  value: T
}

class NumberBox implements Box<Number> {
  value: Number = 1
}

function consume(box: Box<String>): void {}
function forward(): void {
  consume(new NumberBox())
}
"#,
        "argument-type",
    );
}

#[test]
fn substitutes_generic_arguments_through_interface_inheritance() {
    assert_code(
        r#"
interface Box<T> {
  value: T
}

interface Pair<A, B> extends Box<B> {
  second: A
}

class Invalid implements Pair<String, Number> {
  value: String = ""
  second: String = ""
}
"#,
        "implements-member-type",
    );
}
