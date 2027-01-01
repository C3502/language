use super::common::*;

// ----------------------------------------------------------------------
// Classes, interfaces, and access control
// ----------------------------------------------------------------------

#[test]
fn async_methods_implement_promise_interface_methods() {
    check_clean(
        r#"
import type { Error } from "std";
import type { Promise } from "std/async";
class DbError extends Error {}
interface Database {
  query(sql: String): Promise<String, DbError>;
  dispose(): Promise<void>;
}
class MockDatabase implements Database {
  async query(sql: String): Promise<String, DbError> { return sql; }
  async dispose(): Promise<void> {}
}
"#,
    );

    check_with_error(
        r#"
import type { Error } from "std";
import type { Promise } from "std/async";
class DbError extends Error {}
class OtherError extends Error {}
interface Database {
  query(sql: String): Promise<String, DbError>;
}
class BadDatabase implements Database {
  async query(sql: String): Promise<String, OtherError> { return sql; }
}
"#,
        "E3014",
    );
}

#[test]
fn class_must_implement_abstract_members() {
    let output = check_with_error(
        r#"
abstract class Base {
  abstract name(): String;
}
class Missing extends Base {}
"#,
        "E3010",
    );
    assert!(output.has_errors());

    check_clean(
        r#"
abstract class Base {
  abstract name(): String;
}
class Good extends Base {
  name(): String { return "ok"; }
}
abstract class StillAbstract extends Base {}
"#,
    );
}

#[test]
fn inherited_method_overloads_remain_visible_when_partially_overridden() {
    check_clean(
        r#"
class Base {
  foo(x: Int): Int { return x; }
  foo(x: String): String { return x; }
}
class Sub extends Base {
  foo(x: Int): Int { return x + 1; }
}
const from_int: Int = Sub().foo(1);
const from_string: String = Sub().foo("ok");
const as_base: String = (Sub() as Base).foo("ok");
"#,
    );

    check_with_error(
        r#"
class Base {
  foo(x: Int): Int { return x; }
}
class Sub extends Base {
  foo(x: Int): String { return "bad"; }
}
"#,
        "E3014",
    );
}

#[test]
fn accessor_contracts_preserve_read_and_write_capabilities() {
    // Overriding only one accessor keeps the other direction inherited from
    // the concrete base class, both for checking and member lookup.
    check_clean(
        r#"
class Base {
  public _value: Int = 0
  get value(): Int { return this._value }
  set value(next: Int) { this._value = next }
}
class Child extends Base {
  set value(next: Int) { this._value = next + 1 }
}
let child = Child();
const read_value: Int = child.value;
child.value = 2;
"#,
    );
    check_clean(
        r#"
class Base {
  get value(): Int { return 1; }
  set value(next: Int) {}
}
class Child extends Base {
  get value(): Int { return 2; }
}
let child = Child();
const read_value: Int = child.value;
child.value = 2;
"#,
    );
    check_clean(
        r#"
class ReadOnlyBase {
  get x(): Int { return 1; }
}
class AddsSetter extends ReadOnlyBase {
  set x(value: Int) {}
}
let with_setter = AddsSetter();
const read_x: Int = with_setter.x;
with_setter.x = 2;
class WriteOnlyBase {
  set x(value: Int) {}
}
class AddsGetter extends WriteOnlyBase {
  get x(): Int { return 1; }
}
let with_getter = AddsGetter();
const read_y: Int = with_getter.x;
with_getter.x = 2;
"#,
    );

    // An abstract/interface direction is not implemented just because the
    // opposite concrete accessor exists.
    check_with_error(
        r#"
interface I {
  get x(): Int;
}
class Sub implements I {
  set x(value: Int) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
abstract class Base {
  abstract get x(): Int;
}
class Sub extends Base {
  set x(value: Int) {}
}
"#,
        "E3010",
    );
    check_with_error(
        r#"
interface I {
  set x(value: Int);
}
class Sub implements I {
  get x(): Int { return 1; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
abstract class Base {
  abstract set x(value: Int);
}
class Sub extends Base {
  get x(): Int { return 1; }
}
"#,
        "E3010",
    );

    // A field shadows the whole property; a readonly field cannot implement a
    // writable interface field or accessor.
    check_with_error(
        r#"
interface I {
  x: Int;
}
class Sub implements I {
  readonly x: Int = 1;
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
interface I {
  x: Int;
}
class Sub implements I {
  get x(): Int { return 1; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
  set x(value: Int) {}
}
class Sub extends Base {
  readonly x: Int = 1;
}
"#,
        "E3014",
    );

    // Existing getter/setter overrides remain type- and visibility-checked.
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  get x(): String { return "bad"; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  set x(value: Int) {}
}
class Sub extends Base {
  set x(value: String) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  private get x(): Int { return 2; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  set x(value: String) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  set x(value: Int) {}
}
class Sub extends Base {
  get x(): String { return "bad"; }
}
"#,
        "E3014",
    );

    // A write-only accessor cannot be read and a read-only one cannot be
    // assigned even after effective-property merging.
    check_with_error(
        r#"
class WriteOnly {
  set x(value: Int) {}
}
let write_only = WriteOnly();
const value: Int = write_only.x;
"#,
        "E3043",
    );
    check_with_error(
        r#"
class ReadOnly {
  get x(): Int { return 1; }
}
let read_only = ReadOnly();
read_only.x = 2;
"#,
        "E3046",
    );
}

#[test]
fn constructor_definite_assignment_is_path_sensitive() {
    check_with_error(
        r#"
class Late {
  x: Int;
  constructor() {
    return;
    this.x = 1;
  }
}
"#,
        "E3071",
    );
    check_with_error(
        r#"
class ReadBeforeWrite {
  x: Int;
  constructor() {
    let y = this.x;
    this.x = 1;
  }
}
"#,
        "E3070",
    );
    check_with_error(
        r#"
class OrdinaryParameter {
  x: Int;
  constructor(x: Int) {}
}
"#,
        "E3071",
    );
    check_clean(
        r#"
class ParameterProperty {
  constructor(public x: Int) {}
}
class Branches {
  x: Int;
  constructor(c: Boolean) {
    if (c) {
      this.x = 1;
    } else {
      this.x = 2;
    }
  }
}
"#,
    );
}

#[test]
fn interface_default_method_satisfies_implementation() {
    check_clean(
        r#"
interface Greeter {
  greeting(): String { return "hello"; }
  name(): String;
}
class Person implements Greeter {
  name(): String { return "Ada"; }
}
"#,
    );
}

#[test]
fn conflicting_interface_default_methods_are_reported() {
    check_with_error(
        r#"
interface Left {
  value(): Int { return 1; }
}
interface Right {
  value(): Int { return 2; }
}
class Both implements Left, Right {}
"#,
        "E3011",
    );

    check_clean(
        r#"
interface Left {
  value(): Int { return 1; }
}
interface Right {
  value(): Int { return 2; }
}
class Resolved implements Left, Right {
  value(): Int { return 3; }
}
"#,
    );
}

#[test]
fn class_implements_requires_object_interface() {
    check_with_error(
        r#"
class Plain {}
class Bad implements Plain {}
"#,
        "E3003",
    );
}

#[test]
fn private_and_protected_member_access_is_checked() {
    check_with_error(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
}
let vault = Vault();
let leaked = vault.secret;
"#,
        "E3044",
    );
    check_with_error(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
}
let vault = Vault();
let leaked = vault.guarded;
"#,
        "E3044",
    );
    check_clean(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
  read(): Int { return this.secret + this.guarded; }
}
class Child extends Vault {
  childRead(): Int { return this.guarded; }
}
let vault = Vault();
let ok = vault.read();
"#,
    );
}

#[test]
fn private_constructor_cannot_be_called_with_or_without_new() {
    check_with_error("const x = new Int();", "E3048");
    check_with_error("const x = Int();", "E3048");
    check_with_error(
        r#"
class Singleton {
  private constructor() {}
}
const instance = Singleton();
"#,
        "E3048",
    );
    check_with_error(
        r#"
class Singleton {
  private constructor() {}
}
const instance = new Singleton();
"#,
        "E3048",
    );
}

#[test]
fn abstract_class_cannot_be_instantiated() {
    check_with_error(
        r#"
abstract class Shape {}
const shape = Shape();
"#,
        "E3049",
    );
}

#[test]
fn cyclic_class_and_interface_inheritance_are_reported() {
    check_with_error(
        r#"
class A extends B {}
class B extends A {}
"#,
        "E3002",
    );
    check_with_error(
        r#"
interface A extends B {}
interface B extends A {}
"#,
        "E3008",
    );
}
