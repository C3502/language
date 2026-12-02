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
fn reads_interface_class_and_object_literal_index_signatures() {
    resolve_ok(
        r#"
interface Dict {
  [key: String]: Number
}

class Store {
  [key: String]: Number
}

type DictValue = Dict["x"]
const dictValue: DictValue = 1

function readInterface(dict: Dict): Number {
  return dict["x"]
}

function readInterfaceDynamic(dict: Dict, key: String): Number {
  return dict[key]
}

function readClass(store: Store): Number {
  return store["x"]
}

function readLiteral(dict: { [key: String]: Number }): Number {
  return dict["x"]
}
"#,
    );

    assert_code(
        r#"
interface Dict {
  [key: String]: Number
}

function invalid(dict: Dict): void {
  const value: String = dict["x"]
}
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
function invalid(dict: { [key: String]: Number }): void {
  const value: String = dict["x"]
}
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn checks_index_signature_writes_and_readonly_signatures() {
    resolve_ok(
        r#"
interface Dict {
  [key: String]: Number
}

class Store {
  [key: String]: Number
}

function writeInterface(dict: Dict): void {
  dict["x"] = 1
  dict["y"] = 2
}

function writeInterfaceDynamic(dict: Dict, key: String): void {
  dict[key] = 1
}

function writeClass(store: Store): void {
  store["x"] = 1
}
"#,
    );

    assert_code(
        r#"
interface Dict {
  [key: String]: Number
}

function invalidValue(dict: Dict): void {
  dict["x"] = "wrong"
}
"#,
        "assignment-type-mismatch",
    );

    assert_code(
        r#"
class Store {
  [key: String]: Number
}

function invalidValue(store: Store): void {
  store["x"] = "wrong"
}
"#,
        "assignment-type-mismatch",
    );

    assert_code(
        r#"
interface ReadonlyDict {
  readonly [key: String]: Number
}

function invalidWrite(dict: ReadonlyDict): void {
  dict["x"] = 1
}
"#,
        "readonly-assignment",
    );

    assert_code(
        r#"
class ReadonlyStore {
  readonly [key: String]: Number
}

function invalidWrite(store: ReadonlyStore): void {
  store["x"] = 1
}
"#,
        "readonly-assignment",
    );
}

#[test]
fn selects_matching_index_signature_and_keeps_missing_member_diagnostics() {
    resolve_ok(
        r#"
interface Mixed {
  [key: String]: Number
  [index: Number]: String
}

type ByName = Mixed["name"]
type ByIndex = Mixed[Number]

const byName: ByName = 1
const byIndex: ByIndex = "value"

function read(mixed: Mixed, key: Number): void {
  const name: Number = mixed["name"]
  const indexed: String = mixed[key]
}
"#,
    );

    assert_code(
        r#"
interface Plain {
  name: String
}

type Missing = Plain["missing"]
const value: Missing = 1
"#,
        "indexed-access-member-missing",
    );
}

#[test]
fn evaluates_mapped_types_over_finite_key_unions() {
    resolve_ok(
        r#"
import { Optional, Union } from "std"

type Keys = Union<"a", "b">
type Flags = { [K in Keys]?: Boolean }
type RequiredFlags = { [K in Keys]: Boolean }
type ReadonlyFlags = { readonly [K in Keys]: Boolean }

type FlagA = Flags["a"]
const optionalFlag: Optional<Boolean> = undefined
const requiredFlag: Boolean = true

function readFlags(flags: Flags): void {
  const a: Optional<Boolean> = flags["a"]
  const b: Optional<Boolean> = flags.b
}

function readRequired(flags: RequiredFlags): Boolean {
  return flags["a"]
}

function writeRequired(flags: RequiredFlags): void {
  flags["a"] = true
}
"#,
    );

    assert_code(
        r#"
import { Union } from "std"

type Keys = Union<"a", "b">
type RequiredFlags = { [K in Keys]: Boolean }

function invalidValue(flags: RequiredFlags): void {
  flags["a"] = "wrong"
}
"#,
        "assignment-type-mismatch",
    );

    assert_code(
        r#"
import { Union } from "std"

type Keys = Union<"a", "b">
type ReadonlyFlags = { readonly [K in Keys]: Boolean }

function invalidWrite(flags: ReadonlyFlags): void {
  flags["a"] = true
}
"#,
        "readonly-assignment",
    );

    assert_code(
        r#"
import { Union } from "std"

type Keys = Union<"a", "b">
type RequiredFlags = { [K in Keys]: Boolean }

function invalidRead(flags: RequiredFlags): void {
  const value: String = flags["a"]
}
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn instantiates_mapped_value_types_that_reference_the_key_parameter() {
    resolve_ok(
        r#"
import { Union } from "std"

interface Source {
  name: String
  count: Number
}

type Selected = { [K in Union<"name", "count">]: Source[K] }

function readSelected(selected: Selected): void {
  const name: String = selected["name"]
  const count: Number = selected.count
}
"#,
    );

    assert_code(
        r#"
import { Union } from "std"

interface Source {
  name: String
  count: Number
}

type Selected = { [K in Union<"name", "count">]: Source[K] }

function invalidRead(selected: Selected): void {
  const name: Number = selected["name"]
}
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import { Union } from "std"

interface Source {
  name: String
  count: Number
}

type Selected = { [K in Union<"name", "count">]: Source[K] }

function invalidValue(selected: Selected): void {
  selected["name"] = 1
}
"#,
        "assignment-type-mismatch",
    );
}

#[test]
fn evaluates_mapped_types_with_enum_keys() {
    resolve_ok(
        r#"
enum Mode {
  Fast = 0,
  Safe,
}

type ByMode = { [K in Mode]: Boolean }

function read(byMode: ByMode): void {
  const fast: Boolean = byMode["Fast"]
  const safe: Boolean = byMode.Safe
}
"#,
    );

    assert_code(
        r#"
enum Mode {
  Fast = 0,
  Safe,
}

type ByMode = { [K in Mode]: Boolean }

function invalidWrite(byMode: ByMode): void {
  byMode["Fast"] = "wrong"
}
"#,
        "assignment-type-mismatch",
    );

    assert_code(
        r#"
import { Union } from "std"

enum Mode {
  Fast = 0,
  Safe,
}

type ByMode = { [K in Mode]: Boolean }
type Missing = ByMode["Missing"]
const value: Missing = true
"#,
        "indexed-access-member-missing",
    );
}

#[test]
fn keeps_mapped_types_consistent_with_interface_and_class_shapes() {
    resolve_ok(
        r#"
import { Union } from "std"

type Keys = Union<"a", "b">
type Flags = { [K in Keys]: Boolean }
type AliasShape = { a: Boolean; b: Boolean }
interface FlagShape {
  a: Boolean
  b: Boolean
}

function mappedToAlias(flags: Flags): AliasShape {
  return flags
}

function aliasToMapped(alias: AliasShape): Flags {
  return alias
}

function mappedToInterface(flags: Flags): FlagShape {
  return flags
}

function interfaceToMapped(shape: FlagShape): Flags {
  return shape
}
"#,
    );
}
