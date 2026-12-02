use tsp::{check, CheckDiagnostic, CheckPhase};

fn diagnostics(source: &str) -> Vec<CheckDiagnostic> {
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

fn assert_any_code(source: &str, expected: &[&str]) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            expected
                .iter()
                .any(|code| diagnostic.diagnostic.code.as_deref() == Some(*code))
        }),
        "expected one of {expected:?} for:\n{source}\ngot: {}",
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
fn ordinary_interfaces_forward_transparent_requirements() {
    assert_code(
        r#"
import { Transparent } from "std"

interface A { a: Number }
interface B { b: String }

@Transparent
interface Both<X, Y> extends X, Y {}

interface Ordinary extends Both<A, B> {}

class C implements Ordinary {
  a: Number = 1
}
"#,
        "implements-member-missing",
    );
}

#[test]
fn transparent_constraints_expand_aliases_and_type_parameter_bounds() {
    assert_code(
        r#"
import { Transparent } from "std"

class Base {}
interface A { a: Number }
interface B { b: String }

type Alias = B

@Transparent
interface Both<X, Y> extends X, Y {}

class C<X extends Base> implements Both<X, A> {
  a: Number = 1
}
"#,
        "implements-transparent-invalid",
    );

    assert_code(
        r#"
import { Transparent } from "std"

interface A { a: Number }
interface B { b: String }
type Alias = B

@Transparent
interface Both<X, Y> extends X, Y {}

class D implements Both<A, Alias> {
  a: Number = 1
}
"#,
        "implements-member-missing",
    );
}

#[test]
fn callable_and_construct_interface_inheritance_merges_parent_signatures() {
    assert_ok(
        r#"
class Box {}

interface BaseCtor {
  new (value: Number): Box
  readonly version: Number
}

interface Expected extends BaseCtor {}

declare const ctor: Expected
const box: Box = new ctor(1)

interface SameCtor {
  new (value: Number): Box
  readonly version: Number
}

declare const same: SameCtor
const target: Expected = same

interface BaseFn {
  (value: Number): String
}

interface ChildFn extends BaseFn {}

declare const fn: ChildFn
const result: String = fn(1)
"#,
    );

    assert_code(
        r#"
class Box {}
interface BaseFn {
  (value: Number): String
}
interface ChildFn extends BaseFn {}
declare const fn: ChildFn
const wrong: Number = fn(1)
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn constructor_static_members_inherit_require_public_and_respect_optionality() {
    assert_ok(
        r#"
class Parent {
  static readonly version: Number = 1
}

class Box extends Parent {
  static value: Number = 1
  constructor() { super() }
}

interface Expected {
  new (): Box
  value: Number
  readonly version: Number
}

const ctor: Expected = Box
"#,
    );

    assert_code(
        r#"
class Box {
  private static value: Number = 1
  constructor() {}
}

interface Expected {
  new (): Box
  value: Number
}

const ctor: Expected = Box
"#,
        "initializer-type-mismatch",
    );

    assert_any_code(
        r#"
class Box {}

interface NeedsValue {
  new (): Box
  value: Number
}

interface MaybeValue {
  new (): Box
  value?: Number
}

declare const maybeValue: MaybeValue
const needsValue: NeedsValue = maybeValue
"#,
        &["initializer-type-mismatch", "implements-static-member"],
    );

    assert_ok(
        r#"
class Box {}

interface MaybeMethod {
  new (): Box
  create?(): Number
}

const maybeMethod: MaybeMethod = Box
"#,
    );
}

#[test]
fn static_generic_and_rest_method_contracts_are_checked() {
    assert_any_code(
        r#"
class Box implements Expected {
  static create<T>(value: T): String {
    return "x"
  }

  constructor() {}
}

interface Expected {
  new (): Box
  create<T>(value: T): T
}
"#,
        &["implements-static-member", "argument-type"],
    );

    assert_any_code(
        r#"
class Box implements Expected {
  static create(...values: String[]): String {
    return "x"
  }

  constructor() {}
}

interface Expected {
  new (): Box
  create(...values: Number[]): Number
}
"#,
        &["implements-static-member", "argument-type"],
    );
}

#[test]
fn constructor_static_side_participates_in_variance() {
    assert_ok(
        r#"
class Base {}
class Derived extends Base {}

interface Factory<T> {
  new (): Base
  readonly value: T
}

declare const derived: Factory<Derived>
const base: Factory<Base> = derived

interface Phantom<T> {
  new (): Base
}

declare const phantomDerived: Phantom<Derived>
const phantomBase: Phantom<Base> = phantomDerived
"#,
    );
}

#[test]
fn nested_callable_interfaces_are_structurally_compatible() {
    assert_ok(
        r#"
interface CallbackA {
  (value: Number): String
}

interface CallbackB {
  (value: Number): String
}

interface Expected {
  (callback: CallbackA): Number
}

interface Actual {
  (callback: CallbackB): Number
}

declare const actual: Actual
const expected: Expected = actual
"#,
    );
}

#[test]
fn callable_compatibility_allows_wider_method_constraints_and_rest_parameters() {
    assert_ok(
        r#"
class Base {}

interface Expected {
  <T extends Base>(value: T): T
}

interface Actual {
  <T extends Object>(value: T): T
}

declare const actual: Actual
const expected: Expected = actual
"#,
    );

    assert_ok(
        r#"
interface Expected {
  (value: Number): Number
}

interface Actual {
  (...values: Number[]): Number
}

declare const actual: Actual
const expected: Expected = actual
"#,
    );
}

#[test]
fn generic_callbacks_unions_and_generic_class_returns_are_signature_compatible() {
    assert_ok(
        r#"
import { Optional } from "std"

interface Callback<T, R, Source> {
  (value: T, source: Source): R
}

interface Fold<T, A, Source> {
  (accumulator: A, value: T, source: Source): A
}

interface View<T> {
  read(): T
}

interface BaseArray<T> {
  at(index: Number): Optional<T>
  find(callback: Callback<Optional<T>, Boolean, View<T>>): Optional<T>
  fold<A>(callback: Fold<T, A, View<T>>, initial: A): A
}

declare class ArrayLike<T> implements View<T>, BaseArray<T> {
  read(): T
  at(index: Number): Optional<T>
  find(callback: Callback<Optional<T>, Boolean, ArrayLike<T>>): Optional<T>
  fold<A>(callback: Fold<T, A, ArrayLike<T>>, initial: A): A
}

declare class Box<T> {
  readonly value: T
}

interface BaseFactory {
  make<U>(value: U): Box<Optional<U>>
}

declare class Factory implements BaseFactory {
  make<U>(value: U): Box<Optional<U>>
}
"#,
    );
}
