use tsp::check;

fn diagnostics(source: &str) -> Vec<tsp::Diagnostic> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic)
        .collect()
}

fn assert_ok(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to type-check:\n{source}\ngot {diagnostics:#?}"
    );
}

fn assert_mismatch(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.code.as_deref(),
                Some("initializer-type-mismatch" | "implements-member-type" | "argument-type")
            )
        }),
        "expected a type mismatch:\n{source}\ngot {diagnostics:#?}"
    );
}

#[test]
fn inherited_generic_class_members_substitute_base_arguments() {
    assert_mismatch(
        r#"
class Base<T> {
  constructor(public value: T) {}
}

class StringBox extends Base<String> {}

type Value = StringBox["value"]
const invalid: Value = 1
"#,
    );

    assert_ok(
        r#"
class Base<T> {
  constructor(public readonly value: T) {}
}

class Middle<T> extends Base<T> {}
class StringBox extends Middle<String> {}

type Value = StringBox["value"]
const valid: Value = "value"
"#,
    );

    assert_mismatch(
        r#"
class Base<T> {
  constructor(public readonly value: T) {}
}

class Middle<T> extends Base<T> {}
class StringBox extends Middle<String> {}

type Value = StringBox["value"]
const invalid: Value = 1
"#,
    );

    assert_mismatch(
        r#"
interface HasValue {
  readonly value: String
}

class Base<T> {
  constructor(public readonly value: T) {}
}

class Child extends Base<Number> implements HasValue {}
"#,
    );

    assert_mismatch(
        r#"
interface HasValue {
  readonly value: String
}

class Base<T> {
  constructor(public readonly value: T) {}
}

class Middle<T> extends Base<T> {}
class Child extends Middle<Number> implements HasValue {}
"#,
    );
}

#[test]
fn generic_callable_interface_preserves_parameter_constraints() {
    assert_mismatch(
        r#"
interface Identity {
  <T>(value: T): T
}

function bad<T extends Number>(value: T): T {
  return value
}

const id: Identity = bad
"#,
    );

    assert_ok(
        r#"
interface Identity {
  <T>(value: T): T
}

function good<T>(value: T): T {
  return value
}

const id: Identity = good
"#,
    );

    assert_mismatch(
        r#"
interface Identity {
  <T extends Object>(value: T): T
}

function bad<T extends Number>(value: T): T {
  return value
}

const id: Identity = bad
"#,
    );

    assert_ok(
        r#"
interface NumberIdentity {
  <T extends Number>(value: T): T
}

function good<T>(value: T): T {
  return value
}

const id: NumberIdentity = good
"#,
    );

    assert_ok(
        r#"
interface ConstrainedIdentity<T> {
  <U extends T>(value: U): U
}

function numberIdentity<U extends Number>(value: U): U {
  return value
}

const id: ConstrainedIdentity<Number> = numberIdentity
"#,
    );

    assert_mismatch(
        r#"
interface ConstrainedIdentity<T> {
  <U extends T>(value: U): U
}

function numberIdentity<U extends Number>(value: U): U {
  return value
}

const id: ConstrainedIdentity<String> = numberIdentity
"#,
    );

    assert_mismatch(
        r#"
interface Identity {
  <T>(value: T): T
}

function erased(value: unknown): unknown {
  return value
}

const id: Identity = erased
"#,
    );

    assert_mismatch(
        r#"
interface Identity {
  <T>(value: T): T
}

const id: Identity = (value: unknown) => value
"#,
    );
}

#[test]
fn callable_interfaces_follow_parameter_contravariance_and_return_covariance() {
    assert_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Mapper {
  (value: Base): Base
}

interface Consumer {
  (value: Derived): Base
}

const mapper: Mapper = (value: Base) => new Derived()
const consumer: Consumer = (value: Base) => new Base()
"#,
    );

    assert_mismatch(
        r#"
class Base {}
class Derived extends Base {}

interface Mapper {
  (value: Base): Base
}

const mapper: Mapper = (value: Derived) => new Base()
"#,
    );
}

#[test]
fn generic_interface_heritage_keeps_variance() {
    assert_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: T
}

interface DerivedBox extends Box<Derived> {}

function accept(value: Box<Base>): void {}
function run(value: DerivedBox): void {
  accept(value)
}
"#,
    );

    assert_mismatch(
        r#"
class Base {}
class Derived extends Base {}

interface MutableBox<T> {
  value: T
}

interface DerivedMutableBox extends MutableBox<Derived> {}

function accept(value: MutableBox<Base>): void {}
function run(value: DerivedMutableBox): void {
  accept(value)
}
"#,
    );

    assert_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: T
}

interface MiddleBox<T> extends Box<T> {}
interface DerivedBox extends MiddleBox<Derived> {}

function accept(value: Box<Base>): void {}
function run(value: DerivedBox): void {
  accept(value)
}
"#,
    );

    assert_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Box<T> {
  readonly value: T
}

interface DerivedBox<T> extends Box<T> {}

function accept(value: Box<Base>): void {}
function run(value: DerivedBox<Derived>): void {
  accept(value)
}
"#,
    );

    assert_mismatch(
        r#"
class Base {}
class Derived extends Base {}

interface MutableBox<T> {
  value: T
}

interface MiddleMutableBox<T> extends MutableBox<T> {}
interface DerivedMutableBox extends MiddleMutableBox<Derived> {}

function accept(value: MutableBox<Base>): void {}
function run(value: DerivedMutableBox): void {
  accept(value)
}
"#,
    );
}
