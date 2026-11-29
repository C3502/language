use tsp::{check, CheckPhase};

fn expect_resolve_ok(source: &str) {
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

fn expect_resolve_code(source: &str, expected: &str) {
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
fn reads_interface_and_class_members_through_intersections() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface Left {
  left: Number
}

interface Right {
  right: String
}

class ClassLeft {
  left: Number = 1
}

class ClassRight {
  right: String = ""
}

function readInterfaces(value: Intersection<Left, Right>): Number {
  const text: String = value.right
  return value.left
}

function readClasses(value: Intersection<ClassLeft, ClassRight>): String {
  const count: Number = value.left
  return value.right
}
"#,
    );
}

#[test]
fn types_intersection_member_reads_for_assignability() {
    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface Left {
  left: Number
}

interface Right {
  right: String
}

function read(value: Intersection<Left, Right>): void {
  const wrong: Number = value.right
}
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn calls_call_signatures_from_all_intersection_members() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface NumberCall {
  (value: Number): String
}

interface StringCall {
  (value: String): Number
}

function callBoth(value: Intersection<NumberCall, StringCall>): void {
  const text: String = value(1)
  const count: Number = value("value")
}
"#,
    );
}

#[test]
fn types_intersection_call_signature_results() {
    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface NumberCall {
  (value: Number): String
}

interface StringCall {
  (value: String): Number
}

function callBoth(value: Intersection<NumberCall, StringCall>): void {
  const wrong: Number = value(1)
}
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn rejects_arguments_that_match_no_intersection_call_signature() {
    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface NumberCall {
  (value: Number): String
}

interface StringCall {
  (value: String): Number
}

function callBoth(value: Intersection<NumberCall, StringCall>): void {
  value(true)
}
"#,
        "argument-type",
    );
}

#[test]
fn intersects_readonly_property_types_instead_of_collapsing_the_receiver() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface Broad {
  readonly value: Number
}

interface Narrow {
  readonly value: 1
}

interface Disjoint {
  readonly value: String
}

interface LeftValue {
  left: Number
}

interface RightValue {
  right: String
}

interface LeftHolder {
  readonly nested: LeftValue
}

interface RightHolder {
  readonly nested: RightValue
}

function readNarrow(value: Intersection<Broad, Narrow>): 1 {
  return value.value
}

function acceptNever(value: never): void {}

function readDisjoint(value: Intersection<Broad, Disjoint>): void {
  acceptNever(value.value)
}

function readNested(value: Intersection<LeftHolder, RightHolder>): Number {
  const text: String = value.nested.right
  return value.nested.left
}
"#,
    );
}

#[test]
fn diagnoses_non_equivalent_mutable_properties() {
    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface Text {
  value: String
}

interface Count {
  value: Number
}

type Conflict = Intersection<Text, Count>
"#,
        "intersection-member-conflict",
    );

    expect_resolve_code(
        r#"
import { Transparent } from "std/ast"

interface Text {
  value: String
}

interface Count {
  value: Number
}

@Transparent
interface Both<A, B> extends A, B {}

type Conflict = Both<Text, Count>
"#,
        "intersection-member-conflict",
    );
}

#[test]
fn accepts_equivalent_mutable_properties_and_preserves_intersection_readonly() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface CountA {
  value: Number
}

interface CountB {
  value: Number
}

function read(value: Intersection<CountA, CountB>): Number {
  return value.value
}
"#,
    );

    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface CountA {
  readonly value: Number
}

interface CountB {
  readonly value: Number
}

function write(value: Intersection<CountA, CountB>): void {
  value.value = 1
}
"#,
        "readonly-assignment",
    );
}

#[test]
fn merges_method_overloads_and_compatible_return_types() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface NumberMapper {
  map(value: Number): Number
  same(value: Number): Number
}

interface StringMapper {
  map(value: String): String
  same(value: Number): 1
}

function use(value: Intersection<NumberMapper, StringMapper>): void {
  const count: Number = value.map(1)
  const text: String = value.map("value")
  const one: 1 = value.same(1)
}
"#,
    );
}

#[test]
fn substitutes_generic_members_across_intersection_members() {
    expect_resolve_ok(
        r#"
import type { Intersection } from "std"

interface ReadonlyBox<T> {
  readonly value: T
}

interface NumericBox extends ReadonlyBox<Number> {}

interface LiteralBox extends ReadonlyBox<1> {}

interface Mapper<T> {
  map(value: T): T
}

function read(value: Intersection<NumericBox, LiteralBox>): 1 {
  return value.value
}

function map(value: Intersection<Mapper<Number>, Mapper<String>>): void {
  const count: Number = value.map(1)
  const text: String = value.map("value")
}
"#,
    );
}

#[test]
fn rejects_method_arguments_that_match_no_intersection_member() {
    expect_resolve_code(
        r#"
import type { Intersection } from "std"

interface NumberMapper {
  map(value: Number): Number
}

interface StringMapper {
  map(value: String): String
}

function use(value: Intersection<NumberMapper, StringMapper>): void {
  value.map(true)
}
"#,
        "argument-type",
    );
}

#[test]
fn exposes_members_of_transparent_interface_intersections() {
    expect_resolve_ok(
        r#"
import { Transparent } from "std/ast"

interface Left {
  left: Number
}

interface Right {
  right: String
}

@Transparent
interface Both<A, B> extends A, B {}

function read(value: Both<Left, Right>): Number {
  const text: String = value.right
  return value.left
}
"#,
    );
}
