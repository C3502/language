use super::common::*;

// ----------------------------------------------------------------------
// `for` target and `await using` initializer typing (P0-3)
// ----------------------------------------------------------------------

#[test]
fn for_initializer_enforces_lvalue_mutability_only_for_lvalues() {
    check_clean(
        r#"
function reset(): void {}
let counter = 0;
for (counter = 1; false; ) {
}
for (counter; false; ) {
}
for (reset(); false; ) {
}
"#,
    );
    check_with_error(
        r#"
const fixed = 1;
for (fixed; false; ) {
}
"#,
        "E3046",
    );
}

#[test]
fn annotated_await_using_initializer_is_awaited_before_assignment() {
    check_clean(
        r#"
import { Promise } from "std/async";
class AsyncResource {
  async dispose(): Promise<void> {}
}
async function create(): Promise<AsyncResource> {
  return new AsyncResource();
}
async function f(): Promise<void> {
  await using direct: AsyncResource = new AsyncResource();
  await using awaited: AsyncResource = create();
}
"#,
    );
    check_with_error(
        r#"
import { Promise } from "std/async";
class AsyncResource {
  async dispose(): Promise<void> {}
}
async function f(): Promise<void> {
  await using wrong: Int = new AsyncResource();
}
"#,
        "E3055",
    );
}

#[test]
fn generic_collection_constructors_and_array_overloads_infer_cleanly() {
    check_clean(
        r#"
import { Array, Iterable, Map, Set } from "std/collections";

function checkSet(): Int {
  const set: Set<Int> = new Set<Int>([1, 2, 2]);
  return set.size
}

function checkMap(): Int {
  const map: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]]);
  return map.size
}

function checkIterable(items: Iterable<readonly [String, Int]>): Int {
  return 0
}

function checkIterableCall(): Int {
  return checkIterable([["a", 1], ["b", 2]])
}

function checkArrayFrom(): Int {
  const list: Array<Int> = Array.from([4, 5]);
  return list.length
}

function checkArrayFromMapper(): Int {
  const list: Array<Int> = Array.from([4, 5], (value: Int): Int => value * 2);
  return list.length
}

function checkReduce(): Int {
  return [1, 2, 3].reduce((acc: Int, value: Int): Int => acc + value, 0)
}

function checkFlatMap(): Int {
  const doubled: Array<Int> = [1, 2].flatMap((value: Int): Array<Int> => [value, value]);
  return doubled.length
}
"#,
    );
}

#[test]
fn constructor_generic_constraints_substitute_class_type_arguments() {
    check_clean(
        r#"
class Box<K> {
  constructor<U extends K>(value: U) {}
}
function make(): Int {
  const box = new Box<Int>(1);
  return 0
}
"#,
    );
    check_with_error(
        r#"
class Box<K> {
  constructor<U extends K>(value: U) {}
}
function make(): Int {
  const box = new Box<Int>("wrong");
  return 0
}
"#,
        "E3052",
    );
}
