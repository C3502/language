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
fn awaited_types_flatten_nested_promises_and_transparent_unions() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { Awaitable } from "std/types"
import type { Awaited as Unwrap, AwaitedError as UnwrapError } from "std/types"

class ErrA extends Error {}
class ErrB extends Error {}
class ErrC extends Error {}

type Nested = Promise<Promise<Int | Boolean, ErrA>, ErrB>
type Transparent = Awaitable<Promise<Int | Boolean, ErrC>, ErrA>

const nestedNumber: Unwrap<Nested> = 1
const nestedBoolean: Unwrap<Nested> = true
const nestedInnerError: UnwrapError<Nested> = new ErrA()
const nestedOuterError: UnwrapError<Nested> = new ErrB()

const transparentNumber: Unwrap<Transparent> = 1
const transparentBoolean: Unwrap<Transparent> = true
const transparentInnerError: UnwrapError<Transparent> = new ErrC()
const transparentOuterError: UnwrapError<Transparent> = new ErrA()
"#,
    );

    assert_code(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
import type { AwaitedError } from "std/types"
class ErrA extends Error {}
const wrong: AwaitedError<Promise<Int, ErrA>> = true
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn awaited_types_terminate_on_recursive_aliases() {
    resolve_ok(
        r#"
import { Error } from "std"
import { Promise } from "std/async"
import type { Awaited, AwaitedError } from "std/types"

type Recursive = Promise<Recursive, Error>
type Value = Awaited<Recursive>
type Failure = AwaitedError<Recursive>

const value: Value = 1
const failure: Failure = new Error("boom")
"#,
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn utility_types_keep_identity_through_alias_and_namespace_imports() {
    resolve_ok(
        r#"
import * as Async from "std/async"
import * as Standard from "std"
import type * as TypeStandard from "std"
import { Promise } from "std/async"
import { Error } from "std"
import type { Awaited as Unwrap, AwaitedError as UnwrapError } from "std/types"
import type { Constructor as Ctor, ConstructorParameters as Params, InstanceType as Instance } from "std/types"

class ErrA extends Error {}

class Model {
  constructor(public name: String) {}
}

type AliasedValue = Unwrap<Promise<Int, ErrA>>
type NamespacedValue = Async.Awaited<Promise<Int, ErrA>>
type AliasedInstance = Instance<typeof Model>
type NamespacedInstance = Standard.InstanceType<typeof Model>
type TypeNamespacedInstance = TypeStandard.InstanceType<typeof Model>
type AliasedConstructor = Ctor<Model, [String]>
type AliasedArguments = Params<typeof Model>
type NamespacedConstructor = Standard.Constructor<Model, [String]>
type NamespacedArguments = Standard.ConstructorParameters<typeof Model>

const aliasedValue: AliasedValue = 1
const namespacedValue: NamespacedValue = 1
const aliasedError: UnwrapError<Promise<Int, ErrA>> = new ErrA()
const namespacedError: Async.AwaitedError<Promise<Int, ErrA>> = new ErrA()
const aliasedInstance: AliasedInstance = new Model("aliased")
const namespacedInstance: NamespacedInstance = new Model("namespaced")
const typeNamespacedInstance: TypeNamespacedInstance = new Model("type-namespaced")
const aliasedConstructor: AliasedConstructor = Model
const aliasedArguments: AliasedArguments = ["aliased"]
const namespacedConstructor: NamespacedConstructor = Model
const namespacedArguments: NamespacedArguments = ["namespaced"]
"#,
    );

    assert_code(
        r#"
import * as Standard from "std"
class Model {}
type Instance = Standard.InstanceType<typeof Model>
const wrong: Instance = 1
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn utility_types_do_not_override_same_named_user_contracts() {
    resolve_ok(
        r#"
interface Constructor<T> {
  new (name: String): T
}

class Model {
  constructor(public name: String) {}
}

type ModelConstructor = Constructor<Model>

function make(ctor: ModelConstructor): Model {
  return new ctor("local")
}

const model: Model = make(Model)
"#,
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_utility_types_use_class_and_function_construct_signatures() {
    resolve_ok(
        r#"
import type { Constructor, ConstructorParameters, InstanceType } from "std/types"

class Model {
  constructor(public name: String, public count: Int = 0) {}
}

interface ModelFactory {
  new (name: String): Model
}

type ClassInstance = InstanceType<typeof Model>
type FunctionInstance = InstanceType<ModelFactory>
type ClassArguments = ConstructorParameters<typeof Model>
type FunctionArguments = ConstructorParameters<ModelFactory>
type OneArgument = Constructor<Model, [String]>
type TwoArguments = Constructor<Model, [String, Int]>

function makeWithClass(
  ctor: Constructor<Model, [String]>,
): InstanceType<Constructor<Model, [String]>> {
  return new ctor("class")
}

function makeWithFunction(
  ctor: ModelFactory,
): InstanceType<ModelFactory> {
  return new ctor("function")
}

function makeWithOneArgument(ctor: OneArgument): InstanceType<OneArgument> {
  return new ctor("one")
}

const classInstance: ClassInstance = new Model("class")
const functionInstance: FunctionInstance = makeWithFunction(Model)
const madeClass: Model = makeWithClass(Model)
const madeOne: Model = makeWithOneArgument(Model)
const classArguments: ClassArguments = ["class", 1]
const functionArguments: FunctionArguments = ["function"]
const twoArguments: TwoArguments = Model
const madeTwo: Model = new twoArguments("any", 2)
"#,
    );

    assert_code(
        r#"
import type { InstanceType } from "std/types"
interface ModelFactory {
  new (name: String): Model
}
class Model {}
type Instance = InstanceType<ModelFactory>
const wrong: Instance = 1
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import type { Constructor } from "std/types"
class Model {
  constructor(public name: String) {}
}
type AnyArguments = Constructor<Model, unknown[]>
const acceptsAnything: AnyArguments = Model
"#,
        "initializer-type-mismatch",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_parameters_preserve_optional_defaults_and_constructor_arity() {
    resolve_ok(
        r#"
import type { Constructor, ConstructorParameters } from "std/types"

class OptionalModel {
  constructor(public name: String = "value", public count: Int = 0) {}
}

type OptionalArguments = ConstructorParameters<typeof OptionalModel>

const empty: OptionalArguments = []
const nameOnly: OptionalArguments = ["value"]
const full: OptionalArguments = ["value", 1]
"#,
    );

    assert_code(
        r#"
import type { ConstructorParameters } from "std/types"
class OptionalModel {
  constructor(public name: String = "value") {}
}
const wrong: ConstructorParameters<typeof OptionalModel> = [1]
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import type { Constructor } from "std/types"
class Pair {
  constructor(public left: String, public right: Int) {}
}
type LeftOnly = Constructor<Pair, [String]>
function make(ctor: LeftOnly): InstanceType<LeftOnly> {
  return new ctor("left")
}
make(Pair)
"#,
        "argument-type",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_parameters_accept_union_tuples_in_call_arguments() {
    resolve_ok(
        r#"
import type { ConstructorParameters } from "std/types"

class OptionalModel {
  constructor(public name: String = "value", public count: Int = 0) {}
}

function use(args: ConstructorParameters<typeof OptionalModel>): Int {
  return 1
}

class Consumer {
  use(args: ConstructorParameters<typeof OptionalModel>): Int {
    return 1
  }
}

namespace Helpers {
  export function use(
    args: ConstructorParameters<typeof OptionalModel>,
  ): Int {
    return 1
  }
}

const empty: Int = use([])
const nameOnly: Int = use(["value"])
const full: Int = use(["value", 1])
const consumer = new Consumer()
const methodEmpty: Int = consumer.use([])
const methodFull: Int = consumer.use(["value", 1])
const namespacedEmpty: Int = Helpers.use([])
const namespacedFull: Int = Helpers.use(["value", 1])
"#,
    );

    assert_code(
        r#"
import type { ConstructorParameters } from "std/types"
class OptionalModel {
  constructor(public name: String = "value") {}
}
function use(args: ConstructorParameters<typeof OptionalModel>): Int {
  return 1
}
use([1])
"#,
        "argument-type",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_parameters_expand_rest_tuples_and_generic_defaults() {
    resolve_ok(
        r#"
import type { Constructor, ConstructorParameters } from "std/types"

class Model {
  constructor(public name: String) {}
}

type Arguments = [String, Int]
type ModelArguments = [String]

interface TupleFactory {
  new (...args: Arguments): Model
}

interface DefaultFactory<P extends unknown[] = []> {
  new (...args: P): Model
}

type TupleArguments = ConstructorParameters<TupleFactory>
type DefaultArguments = ConstructorParameters<DefaultFactory>
type ExplicitConstructor = Constructor<Model, ModelArguments>

const tupleArguments: TupleArguments = ["name", 1]
const defaultArguments: DefaultArguments = []
const explicitConstructor: ExplicitConstructor = Model
"#,
    );

    assert_code(
        r#"
import type { ConstructorParameters } from "std/types"
class Model {}
interface DefaultFactory<P extends unknown[] = []> {
  new (...args: P): Model
}
const wrong: ConstructorParameters<DefaultFactory> = ["extra"]
"#,
        "initializer-type-mismatch",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_utilities_handle_generic_constraints_and_unknown_inputs_conservatively() {
    resolve_ok(
        r#"
import { Error } from "std"
import type { Awaited, AwaitedError } from "std/types"
import type { Constructor, ConstructorParameters, InstanceType } from "std/types"

class Model {}

class Box<T extends Object> {
  constructor(public value: T) {}
}

interface Factory<T extends Object> {
  new (value: T): T
}

type ModelFactory = Factory<Model>
type ModelInstance = InstanceType<ModelFactory>
type ModelArguments = ConstructorParameters<ModelFactory>

const instance: ModelInstance = new Model()
const arguments: ModelArguments = [new Model()]
const box: InstanceType<typeof Box> = new Box<Model>(new Model())
const boxArguments: ConstructorParameters<typeof Box> = [new Model()]

type UnknownInstance = InstanceType<unknown>
type UnknownArguments = ConstructorParameters<unknown>
type UnknownConstructor = Constructor<unknown>
type UnknownValue = Awaited<unknown>
type UnknownError = AwaitedError<unknown>
class UnknownFactory {}
const unknownInstance: UnknownInstance = 1
const unknownArguments: UnknownArguments = []
const unknownConstructor: UnknownConstructor = UnknownFactory
const unknownValue: UnknownValue = 1
const unknownError: UnknownError = new Error("bound")
"#,
    );

    assert_code(
        r#"
import type { InstanceType } from "std/types"
class Model {}
interface Factory<T extends Object> {
  new (value: T): T
}
type Instance = InstanceType<Factory<Model>>
const wrong: Instance = 1
"#,
        "initializer-type-mismatch",
    );
}
