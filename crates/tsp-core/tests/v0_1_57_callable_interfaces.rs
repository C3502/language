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

fn assert_diagnostic_contains(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.diagnostic.message.contains(expected)),
        "expected a diagnostic containing `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn assigns_and_calls_function_and_constructor_signature_interfaces() {
    resolve_ok(
        r#"
interface Mapper {
  (value: Number): String
}

interface GenericMapper<T> {
  (value: T): T
}

interface Ctor {
  new (): User
  create(): User
  readonly version: Number
}

class User {
  static readonly version: Number = 1

  static create(): User {
    return new User()
  }
}

function format(value: Number): String {
  return String(value)
}

function identity<T>(value: T): T {
  return value
}

function numberIdentity(value: Number): Number {
  return value
}

const mapper: Mapper = format
const text: String = mapper(1)

const genericMapper: GenericMapper<Number> = numberIdentity
const count: Number = genericMapper(1)

const ctor: Ctor = User
const first: User = new ctor()
const second: User = ctor()
const created: User = ctor.create()
const version: Number = ctor.version
"#,
    );
}

#[test]
fn rejects_incompatible_function_and_constructor_interface_values() {
    assert_code(
        r#"
interface Mapper {
  (value: Number): String
}

function invalid(value: Number): Number {
  return value
}

const mapper: Mapper = invalid
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Mapper {
  (value: Number): String
}

function format(value: Number): String {
  return String(value)
}

const mapper: Mapper = format
mapper("text")
"#,
        "argument-type",
    );
    assert_code(
        r#"
interface Ctor {
  new (): User
}

class User {}

const ctor: Ctor = User
new ctor(1)
"#,
        "argument-count",
    );
    assert_code(
        r#"
interface Ctor {
  new (): User
}

class User {}

const ctor: Ctor = User
ctor(1)
"#,
        "argument-count",
    );
}

#[test]
fn checks_constructor_interface_static_side_contracts() {
    assert_code(
        r#"
interface Ctor {
  new (): User
  readonly version: Number
}

class User {}

const ctor: Ctor = User
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Ctor {
  new (): User
  create(): User
}

class User {
  static create(): String {
    return "user"
  }
}

const ctor: Ctor = User
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Ctor {
  new (): User
  readonly version: Number
}

class User {
  static readonly version: String = "one"
}

const ctor: Ctor = User
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn keeps_the_five_interface_forms_separate() {
    assert_diagnostic_contains(
        "interface Broken { (): Number; value: Number }",
        "function signature interfaces may only contain call signatures",
    );
    assert_diagnostic_contains(
        "interface Broken { new (): Broken; (): Broken }",
        "function signature and constructor signature interfaces cannot be mixed",
    );
    assert_diagnostic_contains(
        "interface Broken { return Number; value: Number }",
        "type calculation interfaces may only contain local `type` aliases and `return <Type>` members",
    );
    assert_diagnostic_contains(
        "import { Transparent } from \"std/ast\"\n@Transparent interface Broken { value: Number }",
        "must have an empty body",
    );
}

#[test]
fn checks_generic_function_signature_interfaces() {
    resolve_ok(
        r#"
interface Identity {
  <T>(value: T): T
}

function identity<T>(value: T): T {
  return value
}

const map: Identity = identity
const text: String = map("text")
const count: Number = map(1)
"#,
    );
}
