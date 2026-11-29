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

#[test]
fn checks_generic_arguments_in_callable_signature_results_and_parameters() {
    assert_code(
        r#"
interface Box<T> {
  readonly value: T
}

interface Producer {
  (): Box<String>
}

function produceNumber(): Box<Number> {
  return [] as unknown as Box<Number>
}

const producer: Producer = produceNumber
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
interface Box<T> {
  readonly value: T
}

interface Consumer {
  (value: Box<String>): void
}

function consumeNumber(value: Box<Number>): void {}

const consumer: Consumer = consumeNumber
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_callable_interface_properties_as_function_values() {
    resolve_ok(
        r#"
interface Callback {
  (value: Number): String
}

interface Factory {
  make: Callback
}

class FactoryImpl implements Factory {
  make: Callback = (value: Number) => String(value)
}

const factory: Factory = new FactoryImpl()
const factoryText: String = factory.make(1)
const factoryIndexedText: String = factory["make"](1)

const impl = new FactoryImpl()
const implText: String = impl.make(1)
const implIndexedText: String = impl["make"](1)
"#,
    );

    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Factory {
  make: Callback
}

class FactoryImpl implements Factory {
  make: Callback = (value: Number) => String(value)
}

const factory: Factory = new FactoryImpl()
const invalid: Number = factory.make(1)
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Factory {
  make: Callback
}

class FactoryImpl implements Factory {
  make: Callback = (value: Number) => String(value)
}

const factory: Factory = new FactoryImpl()
factory.make("bad")
"#,
        "argument-type",
    );
    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Factory {
  make: Callback
}

class FactoryImpl implements Factory {
  make: Callback = (value: Number) => String(value)
}

const factory: Factory = new FactoryImpl()
factory.make()
"#,
        "argument-count",
    );
    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Factory {
  make: Callback
}

class FactoryImpl implements Factory {
  make: Callback = (value: Number) => String(value)
}

const factory: Factory = new FactoryImpl()
factory["make"]("bad")
"#,
        "argument-type",
    );
}

#[test]
fn checks_class_function_fields_as_function_values() {
    resolve_ok(
        r#"
class Counter {
  arrow = () => 1
  format = (value: Number): String => String(value)
}

const counter = new Counter()
const count: Number = counter.arrow()
const text: String = counter.format(1)
const indexedCount: Number = counter["arrow"]()
const indexedText: String = counter["format"](1)
"#,
    );

    assert_code(
        r#"
class Counter {
  arrow = () => 1
}

const counter = new Counter()
const invalid: String = counter.arrow()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
class Counter {
  format = (value: Number): String => String(value)
}

const counter = new Counter()
counter.format("bad")
"#,
        "argument-type",
    );
    assert_code(
        r#"
class Counter {
  arrow = () => 1
}

const counter = new Counter()
counter.arrow("bad")
"#,
        "argument-count",
    );
    assert_code(
        r#"
class Counter {
  format = (value: Number): String => String(value)
}

const counter = new Counter()
counter["format"]("bad")
"#,
        "argument-type",
    );
}

#[test]
fn preserves_sequence_index_reads_while_supporting_literal_property_calls() {
    resolve_ok(
        r#"
const values = [1, 2]
const first: Number = values[0]
const second: Number = values[1]

interface Callback {
  (value: Number): String
}

interface Holder {
  callback: Callback
}

class HolderImpl implements Holder {
  callback: Callback = (value: Number) => String(value)
}

const holder: Holder = new HolderImpl()
const direct: String = holder.callback(1)
const indexed: String = holder["callback"](1)
"#,
    );

    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Holder {
  callback: Callback
}

class HolderImpl implements Holder {
  callback: Callback = (value: Number) => String(value)
}

const holder: Holder = new HolderImpl()
const invalid: Number = holder["callback"](1)
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Holder {
  callback: Callback
}

class HolderImpl implements Holder {
  callback: Callback = (value: Number) => String(value)
}

const holder: Holder = new HolderImpl()
const invalid: Number = holder.callback(1)
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
interface Callback {
  (value: Number): String
}

interface Holder {
  callback: Callback
}

class HolderImpl implements Holder {
  callback: Callback = (value: Number) => String(value)
}

const holder: Holder = new HolderImpl()
holder["callback"]("bad")
"#,
        "argument-type",
    );
}

#[test]
fn rejects_calls_to_non_callable_member_properties() {
    assert_code(
        r#"
interface Counter {
  value: Number
}

class CounterImpl implements Counter {
  value: Number = 1
}

const counter: Counter = new CounterImpl()
counter.value()
"#,
        "not-callable",
    );
}
