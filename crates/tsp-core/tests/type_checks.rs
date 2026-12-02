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
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn field_initializers_obey_their_declared_types() {
    resolve_ok(r#"class Box { pair: [Number, String] = [1, "ok"]; static label: String = "ok" }"#);
    for source in [
        r#"class Box { value: Number = "wrong" }"#,
        r#"class Box { static value: Number = "wrong" }"#,
        r#"const Box = class { value: Number = "wrong" }"#,
    ] {
        assert_code(source, "initializer-type-mismatch");
    }
}

#[test]
fn indexed_access_requires_a_known_object_contract() {
    for source in [
        r#"type Invalid = unknown[String]; const value: Invalid = "text""#,
        "type Invalid = unknown[0]; let value: Invalid",
        "type Item<T> = T[0]; const value: Item<unknown> = 1",
    ] {
        assert_code(source, "indexed-access-unsupported");
    }
    resolve_ok("type Item<T> = T[0]; const value: Item<[String]> = 'ok'");
}

#[test]
fn checks_literal_assignability_for_variables_returns_assignments_and_casts() {
    resolve_ok(
        r#"
const name: String = "TSP"
let count: Number = 1
count = 2

function answer(): Number {
  return 42
}

const converted = 1 as Number
"#,
    );

    assert_code(r#"const name: String = 1"#, "initializer-type-mismatch");
    assert_code(
        r#"function answer(): Number { return "forty-two" }"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"let count: Number = 1; count = "two""#,
        "assignment-type-mismatch",
    );
    assert_code(r#"const converted = 1 as String"#, "impossible-cast");
}

#[test]
fn checks_default_values_against_parameter_types() {
    resolve_ok(
        r#"
function pick(first: Number, second: Number = first): Number { return second }
const arrow = (value: Number = 0): Number => value
const result: Number = pick(1)
"#,
    );
    for source in [
        r#"function pick(value: Number = "bad"): Number { return value }"#,
        r#"const pick = (value: Number = "bad"): Number => value"#,
        r#"class Box { constructor(value: Number = "bad") {} }"#,
        r#"function pick([value]: [Number] = ["bad"]): Number { return value }"#,
    ] {
        assert_code(source, "parameter-default-type-mismatch");
    }
}

#[test]
fn never_functions_cannot_finish_normally() {
    resolve_ok(
        r#"
function stop(): never { while (true) {} }
function abort(): never { (stop()) }
function terminate(flag: Boolean): Number {
  if (flag) { stop() } else { return 1 }
}
"#,
    );
    assert_code("function stop(): never {}", "missing-return");
    assert_code("function stop(): never { return }", "missing-return-value");
    assert_code(
        r#"
import type { Promise } from "std/async"
async function stop(): Promise<never> {}
"#,
        "missing-return",
    );
}

#[test]
fn checks_array_destructuring_assignment_element_types() {
    resolve_ok(
        r#"
let text: String = "before"
let count: Number = 0;
[text, count] = ["after", 1]
"#,
    );

    assert_code(
        r#"
let text: String = "before";
[text] = [1]
"#,
        "assignment-type-mismatch",
    );
    assert_code(
        r#"
let text: String = "before";
let count: Number = 0;
[text, count] = [1, "wrong"]
"#,
        "assignment-type-mismatch",
    );
    assert_code(
        r#"
let text: String = "before";
let count: Number = 0;
[[text], [count]] = [["after"], ["wrong"]]
"#,
        "assignment-type-mismatch",
    );
    assert_code(
        r#"
import type { ReadonlyArray } from "std/collections"
const values: ReadonlyArray<Number> = [1];
let target: Number = 0;
[values[0]] = [2]
"#,
        "operator-protocol",
    );
    assert_code(
        r#"
const values: readonly [Number] = [1];
let target: Number = 0;
[values[0]] = [2]
"#,
        "operator-protocol",
    );
}

#[test]
fn infers_destructured_variable_and_parameter_types() {
    resolve_ok(
        r#"
import { Array } from "std/collections"

function pairText([first, second]: [Number, String]): String {
  return second
}

const values: Array<Number> = [1]
const [value, ...rest] = values
const numeric: Number = value
const tail: Array<Number> = rest
const [defaulted = 1] = []
const alsoNumeric: Number = defaulted
const [ignoredDefault = "text"] = [1]
const stillNumeric: Number = ignoredDefault
const [first, ...fresh] = [1, 2]
const firstNumber: Number = first
const freshNumbers: Array<Number> = fresh
"#,
    );

    assert_code(
        r#"
const [first, second] = [1, "text"]
const text: String = first
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Array } from "std/collections"
const values: Array<Number> = [1]
const [value] = values
const text: String = value
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
function read([first]: [Number]): String {
  return first
}
"#,
        "return-type-mismatch",
    );
}

#[test]
fn checks_assignment_targets_in_for_each_expression_bindings() {
    resolve_ok(
        r#"
let value: Number = 0
const values: [Number, Number] = [1, 2]
for (value of values) {}
"#,
    );

    assert_code(
        r#"
let value: String = ""
const values: [Number] = [1]
for (value of values) {}
"#,
        "assignment-type-mismatch",
    );
    assert_code(
        r#"
let text: String = ""
const values: [Number] = [1]
for ([text] of [values]) {}
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn skips_checks_when_the_static_type_is_unknown() {
    resolve_ok(
        r#"
import { ExternalType, externalValue } from "./external"
const value: ExternalType = externalValue
"#,
    );
}

#[test]
fn checks_standard_generic_and_strict_null_assignability() {
    resolve_ok(
        r#"
import { Promise } from "std/async"
import { Array } from "std/collections"
import type { ReadonlyArray } from "std/collections"
import { Number as Numeric } from "std"

const numbers: Array<Number> = [1, 2, 3]
const empty: Array<Number> = []
const readonlyNumbers: ReadonlyArray<Number> = numbers
const pair: [Number, String] = [1, "one"]
const pending: Promise<Number> = Promise.resolve(1)
const numeric: Numeric = 1

async function load(): Promise<Number> {
  return 1
}

async function forward(): Promise<Number> {
  return Promise.resolve(1)
}
"#,
    );

    assert_code(
        r#"
import { Array } from "std/collections"
const numbers: Array<Number> = ["one"]
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
const pending: Promise<Number> = Promise.resolve("one")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
const value: [Number, String] = [1, 2]
"#,
        "initializer-type-mismatch",
    );
    assert_code("const value: Number = null", "initializer-type-mismatch");
    assert_code(
        r#"
import type { Number as Numeric } from "std"
const value: Numeric = "one"
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
async function load(): Promise<Number> {
  return "one"
}
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
import { Array } from "std/collections"
function consume(values: Array<Number>): void {}
consume(["one"])
"#,
        "argument-type",
    );
}

#[test]
fn infers_heterogeneous_array_elements_as_internal_unions() {
    resolve_ok(
        r#"
import { Array } from "std/collections"
import { Union } from "std"

const values = [1, "one"]
const first: Union<Number, String> = values[0]
const numbers: Array<Union<Number, String>> = values
"#,
    );

    assert_code(
        r#"
import { Array } from "std/collections"

const values: Array<Number> = [1, "one"]
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn keeps_unknown_at_the_top_of_the_type_lattice() {
    resolve_ok(
        r#"
const value: unknown = 1
const nested: unknown = value
const narrowed = value as Number
"#,
    );

    assert_code(
        "const value: unknown = 1\nconst count: Number = value",
        "initializer-type-mismatch",
    );
}

#[test]
fn infers_nullish_coalescing_from_its_operands() {
    resolve_ok(
        r#"
function label(value?: String): String {
  return value ?? "none"
}

function count(value?: Number): Number {
  return value ?? 0
}
"#,
    );

    assert_code(
        r#"
function label(value?: String): Number {
  return value ?? "none"
}
"#,
        "return-type-mismatch",
    );
}

#[test]
fn expands_type_aliases_with_generic_arguments() {
    resolve_ok(
        r#"
import { Array } from "std/collections"
import { Promise } from "std/async"

class User {}
interface Shape {}

type Primitive = Number
type Alias = Primitive
type Pair = [Number, String]
type UserAlias = User
type ShapeAlias = Shape
type Numbers = Array<Number>
type Pending = Promise<Number>
type Wrapped<T> = T[]
type Nested<T> = Wrapped<T>
type PairAlias<T, U> = [T, U]
type Defaulted<T, U = T> = U[]

const count: Alias = 1
const pair: Pair = [1, "one"]
const user: UserAlias = new User()
const numbers: Numbers = [1, 2]
const pending: Pending = Promise.resolve(1)
const wrapped: Wrapped<String> = ["one"]
const nested: Nested<String> = ["one"]
const genericPair: PairAlias<Number, String> = [1, "one"]
const defaulted: Defaulted<Number> = [1, 2]
"#,
    );

    assert_code(
        "type Count = Number\nconst value: Count = \"one\"",
        "initializer-type-mismatch",
    );
    assert_code(
        "type Count = Number\ntype Alias = Count\nconst value: Alias = \"one\"",
        "initializer-type-mismatch",
    );
    assert_code(
        "type Boxed<T> = T[]\nconst values: Boxed<Number> = [\"one\"]",
        "initializer-type-mismatch",
    );
    assert_code(
        "type Boxed<T> = T[]\ntype Nested<T> = Boxed<T>\nconst values: Nested<Number> = [\"one\"]",
        "initializer-type-mismatch",
    );
    assert_code(
        "type Pair<T, U> = [T, U]\nconst pair: Pair<Number, String> = [1, 2]",
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"
type Pending = Promise<Number>
const pending: Pending = Promise.resolve("one")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        "class User {}\nclass Other {}\ntype Alias = User\nconst user: Alias = new Other()",
        "initializer-type-mismatch",
    );
    assert_code(
        "interface Shape {}\nclass Other {}\ntype Alias = Shape\nconst shape: Alias = new Other()",
        "initializer-type-mismatch",
    );
}

#[test]
fn expands_module_and_type_calculation_local_aliases() {
    resolve_ok(
        r#"
type Count = Number
type Alias = Count

const value: Alias = 1

interface Calculation {
  type InnerCount = Number
  type Saved = InnerCount
  return Saved
}
"#,
    );

    assert_code(
        "type Count = Number\ntype Alias = Count\nconst value: Alias = \"one\"",
        "initializer-type-mismatch",
    );
}

#[test]
fn enforces_generic_type_argument_constraints() {
    resolve_ok(
        r#"
interface Box<T extends Number> {}
class Container<T extends Number> {}
class Pair<T extends Number, U extends String> {}
class Base {}
class Derived extends Base {}
class BaseBox<T extends Base> {}
class Defaulted<T extends Number = Number> {}

type NumericBox<T extends Number> = T[]
type Good = Box<Number>
type GoodPair = Pair<Number, String>

new Container<Number>()
new BaseBox<Derived>()
new Defaulted()
"#,
    );

    assert_code(
        "interface Box<T extends Number> {}\ntype Bad = Box<String>",
        "type-argument-constraint",
    );
    assert_code(
        "class Container<T extends Number> {}\nnew Container<String>()",
        "type-argument-constraint",
    );
    assert_code(
        "class Pair<T extends Number, U extends String> {}\ntype Bad = Pair<Number, Number>",
        "type-argument-constraint",
    );
    assert_code(
        "type NumericBox<T extends Number> = T[]\ntype Bad = NumericBox<String>",
        "type-argument-constraint",
    );
    assert_code(
        r#"
function accept<T extends Number>(value: T): T {
  return value
}
accept<String>("one")
"#,
        "type-argument-constraint",
    );
}

#[test]
fn skips_unknown_generic_constraint_arguments() {
    resolve_ok(
        r#"
import type { External } from "./external"

class Container<T extends Number> {}
new Container<External>()
"#,
    );
}

#[test]
fn allows_safe_casts_along_class_hierarchies_and_from_unknown() {
    resolve_ok(
        r#"
class Base {}
class Derived extends Base {}

const derived: Derived = new Derived()
const base: Base = derived
const narrowed = base as Derived
const widened = derived as Base

const value: unknown = 1
const number = value as Number
const instance = value as Base
"#,
    );

    assert_code(
        "class Base {}\nclass Other {}\nconst value = new Base() as Other",
        "impossible-cast",
    );
    assert_code(
        "class Base {}\nconst value = new Base() as Number",
        "impossible-cast",
    );
}

#[test]
fn checks_implemented_member_types_and_readonly_contracts() {
    resolve_ok(
        r#"
interface Entity {
  id: Number
  readonly label: String
  describe(prefix: String): String
}

class User implements Entity {
  id: Number = 1
  readonly label: String = "user"

  describe(prefix: String): String {
    return prefix
  }
}

interface ReadonlyContract {
  readonly value: Number
}

class MutableValue implements ReadonlyContract {
  value: Number = 1
}

class ReadonlyValue implements ReadonlyContract {
  readonly value: Number = 1
}
"#,
    );

    assert_code(
        r#"
interface Entity {
  id: Number
}

class User implements Entity {
  id: String = "one"
}
"#,
        "implements-member-type",
    );
    assert_code(
        r#"
interface Entity {
  update(id: Number): Number
}

class User implements Entity {
  update(id: String): Number {
    return 1
  }
}
"#,
        "implements-member-type",
    );
    assert_code(
        r#"
interface Entity {
  update(id: Number): String
}

class User implements Entity {
  update(id: Number): Number {
    return 1
  }
}
"#,
        "implements-member-type",
    );
    assert_code(
        r#"
interface MutableContract {
  value: Number
}

class ReadonlyValue implements MutableContract {
  readonly value: Number = 1
}
"#,
        "implements-member-type",
    );
    assert_code(
        r#"
interface Box<T> {
  value: T
}

class NumberBox implements Box<String> {
  value: Number = 1
}
"#,
        "implements-member-type",
    );
}

#[test]
fn instantiates_generic_call_results_from_arguments_and_explicit_types() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

function id<T>(value: T): T {
  return value
}

async function wrap<T>(value: T): Promise<T> {
  return value
}

function defaulted<T = String>(): T {
  return "text"
}

class Service {
  identity<T>(value: T): T {
    return value
  }
}

class Box<T> {
  constructor(public value: T) {}
}

const text: String = id("text")
const numeric: Number = id<Number>(1)
const served: String = new Service().identity("text")
const boxed: Box<String> = new Box("text")
const pending: Promise<String> = wrap("text")
const defaultText: String = defaulted()
"#,
    );

    assert_code(
        r#"
function id<T>(value: T): T {
  return value
}

const numeric: Number = id("text")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
class Service {
  identity<T>(value: T): T {
    return value
  }
}

const numeric: Number = new Service().identity("text")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
class Box<T> {
  constructor(public value: T) {}
}

const numeric: Box<Number> = new Box("text")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"

async function wrap<T>(value: T): Promise<T> {
  return value
}

const pending: Promise<Number> = wrap("text")
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
function defaulted<T = String>(): T {
  return "text"
}

const numeric: Number = defaulted<String>()
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn enforces_the_disposable_resource_protocol() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

class SyncResource {
  dispose(): void {}
}

class AsyncResource {
  dispose(): Promise<void> {
    return Promise.resolve()
  }
}

interface SyncContract {
  dispose(): void
}

interface AsyncContract {
  dispose(): Promise<void>
}

function useSync(value: SyncContract): void {
  using resource = value
}

async function useAsync(value: AsyncContract): Promise<void> {
  await using resource = value
}

using sync = new SyncResource()
await using awaitedSync = new SyncResource()
await using asyncResource = new AsyncResource()
using nothing = null
using missing = undefined
"#,
    );

    assert_code("using resource = 1", "using-resource-type");
    assert_code(r#"using resource = "text""#, "using-resource-type");
    assert_code("using resource = [1]", "using-resource-type");
    assert_code(
        r#"
import { Promise } from "std/async"

class AsyncResource {
  dispose(): Promise<void> {
    return Promise.resolve()
  }
}

using resource = new AsyncResource()
"#,
        "using-resource-type",
    );
    assert_code(
        r#"
interface AsyncContract {
  dispose(): Promise<void>
}

function useAsync(value: AsyncContract): void {
  using resource = value
}
"#,
        "using-resource-type",
    );
    assert_code(
        r#"
class InvalidResource {
  dispose(): Number {
    return 1
  }
}

using resource = new InvalidResource()
"#,
        "using-resource-type",
    );
    assert_code(
        r#"
class RequiredArgumentResource {
  dispose(value: Number): void {}
}

using resource = new RequiredArgumentResource()
"#,
        "using-resource-type",
    );
    assert_code(
        r#"
class PrivateResource {
  private dispose(): void {}
}

using resource = new PrivateResource()
"#,
        "using-resource-type",
    );
    assert_code(
        r#"
import { Promise } from "std/async"

await using resource = Promise.resolve(1)
"#,
        "using-resource-type",
    );
    resolve_ok(
        r#"
import { open } from "./external"

using resource = open()
"#,
    );
}

#[test]
fn rejects_prototype_manipulation_apis_unless_object_is_shadowed() {
    for source in [
        "Object.create(null)",
        "Object.setPrototypeOf(value, prototype)",
        "Object.getPrototypeOf(value)",
        "Object[\"create\"](null)",
    ] {
        assert_code(source, "prototype-api");
    }

    resolve_ok(
        r#"
class Object {
  static create(): Number {
    return 1
  }
}

Object.create()
"#,
    );
    resolve_ok(
        r#"
class Factory {
  create(value: Number): Number {
    return value
  }
}

new Factory().create(1)
"#,
    );
}

#[test]
fn enforces_namespace_export_mutability_and_member_conflicts() {
    resolve_ok(
        r#"
namespace Settings {
  export const version = 1
  export let current = 1
}

const version = Settings.version
Settings.current = 2
"#,
    );

    assert_code(
        r#"
namespace Settings {
  export const version = 1
}

Settings.version = 2
"#,
        "readonly-assignment",
    );
    assert_code(
        r#"
namespace Settings {
  export const version = 1
}

namespace Settings {
  export let version = 2
}
"#,
        "namespace-member-conflict",
    );
    resolve_ok(
        r#"
namespace Models {
  export class Item {}
}

namespace Models {
  export namespace Item {
    export const value = 1
  }
}
"#,
    );
}

#[test]
fn evaluates_type_computation_interfaces_and_internal_unions() {
    resolve_ok(
        r#"
import { Union } from "std"
import { Promise } from "std/async"

interface Identity<T> {
  return T
}

interface Unwrap<T> {
  return match (T) {
    Promise<infer V> => V,
    _ => T,
  }
}

interface Exclude<T, U> {
  return match (T) {
    U => never,
    _ => T,
  }
}

const identity: Identity<Number> = 1
const pending: Unwrap<Promise<Number>> = 2
const union: Union<Number, String> = "value"
const excluded: Exclude<Union<Number, String>, String> = 3
"#,
    );

    assert_code(
        r#"
interface Identity<T> {
  return T
}

const value: Identity<Number> = "wrong"
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Union } from "std"

const value: Union<Number, String> = true
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
import { Promise } from "std/async"

interface Unwrap<T> {
  return match (T) {
    Promise<infer V> => V,
    _ => T,
  }
}

const value: Unwrap<Promise<Number>> = "wrong"
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn wraps_optional_and_nullish_parameters_in_internal_unions() {
    assert_code(
        r#"
function copy(value?: Number): Number {
  const result: Number = value
  return result
}
"#,
        "initializer-type-mismatch",
    );

    resolve_ok(
        r#"
function coalesce(value?: Number): Number {
  return value ?? 0
}

function acceptMissing(value?: Number): void {}
acceptMissing()
acceptMissing(undefined)
"#,
    );
}

#[test]
fn checks_match_result_and_normal_value_paths() {
    assert_code(
        r#"
const flag: Boolean = true
const value: Number = match (flag) {
  true => 1,
  false => "wrong",
}
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
function value(flag: Boolean): Number {
  return match (flag) {
    true => 1,
    false => { Number("2"); },
  }
}
"#,
        "match-missing-value",
    );

    resolve_ok(
        r#"
function value(flag: Boolean): Number {
  return match (flag) {
    true => 1,
    false => { 2 },
  }
}

const ignored = (flag: Boolean): void => {
  match (flag) {
    true => 1,
    false => { Number("2"); },
  }
}
"#,
    );

    resolve_ok(
        r#"
function value(flag: Boolean): Number {
  return match (flag) {
    true => { yield 1 },
    false => {
      if (flag) {
        yield 2
      } else {
        yield 3
      }
    },
  }
}
"#,
    );

    resolve_ok(
        r#"
function value(flag: Boolean): Number {
  return match (flag) {
    true => 1,
    false => 2,
  }
}
"#,
    );
}

#[test]
fn enforces_runtime_match_common_type_and_context_rules() {
    resolve_ok(
        r#"
const flag: Boolean = true
const value = match (flag) {
  true => 1,
  false => 2,
}
const numeric: Number = value
"#,
    );

    assert_code(
        r#"
const flag: Boolean = true
const value: Number = match (flag) {
  true => 1,
  false => "wrong",
}
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
function value(flag: Boolean): Number {
  return match (flag) {
    true => 1,
    false => "wrong",
  }
}
"#,
        "return-type-mismatch",
    );
    assert_code(
        r#"
const flag: Boolean = true
const value = match (flag) {
  true => 1,
  false => "wrong",
}
"#,
        "match-result-type",
    );
}

#[test]
fn checks_yields_on_early_and_fallthrough_match_paths() {
    let source = r#"
function read(flag: Boolean): Number {
  return match (flag) {
    _ => {
      if (flag) { yield 1 }
      yield 2
    },
  }
}
"#;
    resolve_ok(source);
    resolve_ok(&source.replace("yield 1", r#""ignored""#));
    resolve_ok(&source.replace("yield 1", "(yield 1);"));
    assert_code(&source.replace("yield 2", "2;"), "match-missing-value");
    assert_code(
        &source.replace("yield 1", r#"yield "wrong""#),
        "return-type-mismatch",
    );
    assert_code(
        "const result: Number = match (true) { _ => {} }",
        "match-missing-value",
    );
}

#[test]
fn checks_match_results_through_loops_and_finally() {
    resolve_ok(
        r#"
function first(): Number {
  return match (true) { _ => { do { yield 1 } while (false) } }
}
function finalValue(): Number {
  return match (true) {
    _ => { try { yield "discarded" } finally { yield 1 } },
  }
}
function retainValue(): Number {
  return match (true) { _ => { while (false) { yield "unreachable" } yield 1 } }
}
"#,
    );
    assert_code(
        r#"function read(flag: Boolean): Number {
  return match (flag) { _ => { while (flag) { yield 1 } } }
}"#,
        "match-missing-value",
    );
    assert_code(
        r#"function read(flag: Boolean): Number {
  return match (flag) { _ => { for (;;) { if (flag) { break } yield 1 } } }
}"#,
        "match-missing-value",
    );
    assert_code(
        r#"function read(flag: Boolean): Number {
  return match (flag) {
    _ => { try { yield 1 } finally { if (flag) { yield "wrong" } } },
  }
}"#,
        "return-type-mismatch",
    );
}

#[test]
fn types_match_bindings_and_narrows_the_matched_variable() {
    assert_code(
        r#"
function read(value: unknown): Number {
  return match (value) {
    (n: Number) => {
      const wrong: String = n
      const original: Number = value
      return original
    },
    _ => 0,
  }
}
"#,
        "initializer-type-mismatch",
    );

    resolve_ok(
        r#"
function read(value: unknown): Number {
  return match (value) {
    (n: Number) => {
      const original: Number = value
      return n
    },
    _ => 0,
  }
}
"#,
    );

    resolve_ok(
        r#"
function first(values: [Number, String]): Number {
  return match (values) {
    [head, tail] => {
      const number: Number = head
      const text: String = tail
      return number
    },
  }
}
"#,
    );
}

#[test]
fn multi_pattern_bindings_require_a_unique_common_type() {
    resolve_ok(
        r#"
function read(value: unknown): Number {
  return match (value) {
    ((n: Number) || (n: Number)) => n,
    _ => 0,
  }
}
"#,
    );

    assert_code(
        r#"
function read(value: unknown): Number {
  return match (value) {
    ((n: Number) || (n: String)) => {
      return 0
    },
    _ => 0,
  }
}
"#,
        "pattern-binding-type",
    );
}

#[test]
fn infers_match_arm_block_tail_types_from_block_scope() {
    assert_code(
        r#"
function choose(flag: Boolean): String {
  return match (flag) {
    true => {
      const value = 1
      value
    },
    false => "ok",
  }
}
"#,
        "return-type-mismatch",
    );

    resolve_ok(
        r#"
function choose(flag: Boolean): Number {
  match (flag) {
    true => { return 1 },
    false => { return 2 },
  }
}
"#,
    );

    assert_code(
        r#"
function choose(flag: Boolean): Number {
  match (flag) {
    true => { return 1 },
    false => {},
  }
}
"#,
        "missing-return",
    );
}

#[test]
fn selects_the_most_specific_overload_and_rejects_ambiguity() {
    resolve_ok(
        r#"
function pick(value: unknown): String {
  return "wide"
}

function pick(value: Number): Number {
  return value
}

const result: Number = pick(1)
"#,
    );

    assert_code(
        r#"
interface Left {
  left(): void
}

interface Right {
  right(): void
}

class Both implements Left, Right {
  left(): void {}
  right(): void {}
}

function choose(value: Left): String {
  return "left"
}

function choose(value: Right): Number {
  return 1
}

choose(new Both())
"#,
        "ambiguous-overload",
    );
}

#[test]
fn required_positions_after_defaults_determine_call_arity() {
    resolve_ok(
        r#"
function pair(x: Number = 1, y: String): String { return y }
const ok = pair(undefined, "value")
const call = pair
const alsoOk = call(undefined, "value")
"#,
    );
    for source in [
        "function pair(x: Number = 1, y: String): String { return y } pair()",
        "function pair(x: Number = 1, y: String): String { return y } const call = pair; call(1)",
        "class Pair { constructor(x: Number = 1, y: String) {} } new Pair(1)",
        "class Pair { pick(x: Number = 1, y: String): String { return y } } new Pair().pick()",
    ] {
        assert_code(source, "argument-count");
    }
}

#[test]
fn unannotated_defaults_supply_mutable_parameter_types() {
    resolve_ok(
        r#"
function f(x = 1, y = x): Number { x = 2; return y }
const z: Number = f(undefined, 3)
const g = (x = false) => x
const h: Boolean = g(true)
"#,
    );
    for (source, code) in [
        (
            "function f(x = 1): String { return x }",
            "return-type-mismatch",
        ),
        ("f(true); function f(x = 1): void {}", "argument-type"),
        (
            "function f(x = 1, y = x): void {} f(1, true)",
            "argument-type",
        ),
        ("const f = (x = 1) => x; f(true)", "argument-type"),
        (
            "class Box { f(x = 1): void {} } new Box().f(true)",
            "argument-type",
        ),
        (
            "class Box { constructor(x = 1) {} } new Box(true)",
            "argument-type",
        ),
        ("function one(): Number { return 1 }; function perform(cb = one): Number { return cb() }; perform(true)", "argument-type"),
        ("function seed(): Number { return 1 }; const val = seed(); call(true); function call(x = val): void {}", "argument-type"),
        ("function seed(): Number { return 1 }; const val = seed(); class A { constructor(x = val) {} }; new A(true)", "argument-type"),
        ("function seed(): Number { return 1 }; const val = seed(); class A { f(x = val): void {} }; new A().f(true)", "argument-type"),
    ] {
        assert_code(source, code);
    }
}

#[test]
fn captured_defaults_use_the_declaration_scope_for_calls() {
    assert_code(
        "const seed = 1; function pick(x = seed): Number { return x }; { const seed = true; pick(true) }",
        "argument-type",
    );
    use tsp::{check_project_sources, project::ProjectSource};
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "lib.tsp",
            "const seed = 1; export function pick(x = seed): Number { return x }",
        ),
        ProjectSource::new(
            "main.tsp",
            r#"import { pick } from "./lib"; const seed = true; pick(2); pick(true)"#,
        ),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("argument-type")
    );
    assert!(diagnostics[0].diagnostic.message.contains("Number"));
}

#[test]
fn post_test_loops_reach_the_condition_only_after_body_completion() {
    for body in [
        "do { return 1 } while (false)",
        "do { if (ready) { return 1 } else { return 2 } } while (ready)",
        "do { try { break } finally { return 1 } } while (false)",
        "do { do { break } while (ready); return 1 } while (false)",
    ] {
        resolve_ok(&format!("function f(ready: Boolean): Number {{ {body} }}"));
    }
    for body in [
        "do { if (ready) { break } return 1 } while (false)",
        "do { if (ready) { continue } return 1 } while (false)",
        "do { try { return 1 } finally { if (ready) { break } } } while (false)",
    ] {
        assert_code(
            &format!("function f(ready: Boolean): Number {{ {body} }}"),
            "missing-return",
        );
    }
}

#[test]
fn readonly_field_initialization_permission_ends_at_the_closure_boundary() {
    resolve_ok("class Box { readonly n: Number; constructor() { { this.n = 1 } } read(): Number { return this.n } }");
    for source in [
        "class Box { readonly n: Number = 0; later = () => {}; constructor() { this.later = () => { this.n = 1; } } }",
        "class Box { readonly n: Number = 0; later = () => { this.n = 1; } }",
        "class Box { static readonly n: Number = 0; static { const later = () => { Box.n++; } } }",
    ] { assert_code(source, "readonly-assignment"); }
}

#[test]
fn return_paths_use_the_resolved_type_in_the_callable_scope() {
    resolve_ok(
        r#"
import { Promise as Task } from "std/async"
type Unit = void
interface Identity<T> { return T }
function empty(): Unit {}
function done(): Identity<undefined> { return }
async function wait(): Task<Unit> { return }
class Service { finish(): Unit {} }
const finish = (): Unit => {}
const later = async (): Task<Unit> => { return }
"#,
    );
    for source in [
        "type Result = Number\nfunction missing(): Result {}",
        "type T = void\nfunction missing<T>(): T {}",
        "type T = void\nconst missing = <T>(): T => {}",
        "import { Promise as Task } from \"std/async\"\nasync function missing(): Task<never> {}",
    ] {
        assert_code(source, "missing-return");
    }
}

#[test]
fn inferred_fields_widen_only_when_mutable() {
    resolve_ok(
        r#"
interface HasCount { count: Number }
class Counter implements HasCount {
    count = 0
    readonly start = 0
    static label = "base"
}
const value = new Counter()
value.count = 2
Counter.label = "next"
const start: 0 = value.start
type Count = Counter["count"]
const count: Count = 3
"#,
    );
    assert_code(
        "class Box { n: 1 = 1 }; const b = new Box(); b.n = 2",
        "assignment-type-mismatch",
    );
}
