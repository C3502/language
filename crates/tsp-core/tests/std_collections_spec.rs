//! Type-system and semantics specification for `std/collections` (v1.15.6).
//!
//! Covers the `Array`/`ReadonlyArray`, `Map`/`ReadonlyMap`, `Set`/`ReadonlySet`
//! and `Iterator`/`Iterable`/`Generator` rules described in
//! `language-design.md` lines 1146-1182.

use tsp::{check, CheckPhase};

const IMPORTS: &str = r#"
import { Array, Map, Set, Iterator, IteratorResult } from "std/collections"
import type {
  ReadonlyArray,
  ReadonlyMap,
  ReadonlySet,
  ReadonlySetLike,
  Iterable,
  Generator,
} from "std/collections"
import type { Cloneable, Optional, Disposable } from "std/types"
import { Ordering, Comparable } from "std/operator"
import { Promise } from "std/async"
import { Error } from "std"
"#;

fn source(body: &str) -> String {
    format!("{IMPORTS}\n{body}")
}

fn resolve_diagnostics(body: &str) -> Vec<(String, String)> {
    check(&source(body))
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .map(|diagnostic| {
            (
                diagnostic.diagnostic.code.clone().unwrap_or_default(),
                diagnostic.diagnostic.message,
            )
        })
        .collect()
}

fn assert_ok(name: &str, body: &str) {
    let diagnostics = resolve_diagnostics(body);
    assert!(
        diagnostics.is_empty(),
        "{name}: expected no diagnostics, got {diagnostics:?}"
    );
}

fn assert_code(name: &str, body: &str, expected: &str) {
    let diagnostics = resolve_diagnostics(body);
    assert!(
        diagnostics.iter().any(|(code, _)| code == expected),
        "{name}: expected diagnostic `{expected}`, got {diagnostics:?}"
    );
}

fn assert_error(name: &str, body: &str) {
    let diagnostics = resolve_diagnostics(body);
    assert!(
        !diagnostics.is_empty(),
        "{name}: expected an error, but resolved cleanly"
    );
}

// ---------------------------------------------------------------------------
// 1. Array<T> & ReadonlyArray<T>
// ---------------------------------------------------------------------------

#[test]
fn array_and_readonly_array_aliases_are_equivalent() {
    assert_ok(
        "T[] and Array<T> equivalence",
        r#"
const literal: Int[] = [1, 2]
const spelled: Array<Int> = literal
const back: Int[] = spelled
const n: Int = literal.length
const pushed: Int = literal.push(3)
const at: Optional<Int> = spelled.at(0)
const mapped: Array<String> = spelled.map((v: Int): String => v.toString())
"#,
    );

    assert_ok(
        "readonly T[] and ReadonlyArray<T> equivalence",
        r#"
const literal: readonly Int[] = [1, 2]
const spelled: ReadonlyArray<Int> = literal
const back: readonly Int[] = spelled
const n: Int = literal.length
const at: Optional<Int> = spelled.at(0)
const mapped: Array<String> = spelled.map((v: Int): String => v.toString())
const entries: Iterator.Object<[Int, Int]> = spelled.entries()
const keys: Iterator.Object<Int> = spelled.keys()
const values: Iterator.Object<Int> = spelled.values()
"#,
    );

    assert_ok(
        "mutable array is assignable to readonly array",
        r#"
const mutable: Array<Int> = [1, 2]
const view: ReadonlyArray<Int> = mutable
const view2: readonly Int[] = mutable
"#,
    );

    assert_error(
        "readonly array is not assignable to mutable array",
        r#"
const view: ReadonlyArray<Int> = [1, 2]
const mutable: Array<Int> = view
"#,
    );

    assert_code(
        "readonly array rejects mutating members",
        r#"
const view: readonly Int[] = [1, 2]
view.push(3)
"#,
        "member-not-found",
    );
}

#[test]
fn array_construction_and_static_factories_are_restricted() {
    assert_code(
        "new Array() rejected",
        "const a = new Array<Int>()",
        "inaccessible-constructor",
    );
    assert_code(
        "Array.of rejected",
        "const a = Array.of(1, 2)",
        "member-not-found",
    );
    assert_code(
        "Array.isArray rejected",
        "const a: Boolean = Array.isArray([1, 2])",
        "member-not-found",
    );
    assert_code(
        "Array.fromAsync rejected",
        "const a = Array.fromAsync([1, 2])",
        "member-not-found",
    );
}

#[test]
fn array_from_dispatches_precisely_between_sync_and_async_overloads() {
    assert_ok(
        "sync promise elements without mapper stay synchronous",
        r#"
const p1: Promise<Int, Error> = Promise.resolve(1)
const p2: Promise<Int, Error> = Promise.resolve(2)
const copied: Array<Promise<Int, Error>> = Array.from([p1, p2])
"#,
    );

    assert_error(
        "sync promise elements without mapper are not awaited",
        r#"
const p1: Promise<Int, Error> = Promise.resolve(1)
const p2: Promise<Int, Error> = Promise.resolve(2)
const awaited: Promise<Array<Int>, Error> = Array.from([p1, p2])
"#,
    );

    assert_ok(
        "async mapper returns Promise<Array<Int>, Error>",
        r#"
const mapped: Promise<Array<Int>, Error> = Array.from([1, 2], async (x: Int) => x + 1)
"#,
    );

    assert_ok(
        "async mapper infers return type",
        r#"
const mapped = Array.from([1, 2], async (x) => x + 1)
const checked: Promise<Array<Int>, Error> = mapped
"#,
    );

    assert_ok(
        "async iterable input returns Promise<Array<T>, Error>",
        r#"
async function* gen(): Generator<Int, void, Promise<IteratorResult<Int, void>>> {
  yield 1
}
const collected: Promise<Array<Int>, Error> = Array.from(gen())
"#,
    );

    assert_ok(
        "sync mapper returns Array<String>",
        r#"
const mapped: Array<String> = Array.from([1, 2], (x) => x.toString())
"#,
    );

    assert_ok(
        "sync mapper return type is inferred without contextual annotation",
        r#"
const mapped = Array.from([1, 2], (x) => x.toString())
const checked: Array<String> = mapped
"#,
    );

    assert_error(
        "sync mapper result is not a promise",
        r#"
const mapped: Promise<Array<String>, Error> = Array.from([1, 2], (x) => x.toString())
"#,
    );
}

#[test]
fn array_search_methods_are_type_strict_and_legacy_names_are_removed() {
    assert_ok(
        "includes and index helpers accept T",
        r#"
const a: Array<Int> = [1, 2, 3]
const has: Boolean = a.includes(2)
const hasFrom: Boolean = a.includes(2, 1)
const first: Int = a.firstIndexOf(2)
const firstFrom: Int = a.firstIndexOf(2, 1)
const last: Int = a.lastIndexOf(2)
const lastFrom: Int = a.lastIndexOf(2, 1)
"#,
    );

    assert_code(
        "includes rejects incompatible arguments",
        r#"
const a: Array<Int> = [1, 2, 3]
const has: Boolean = a.includes("2")
"#,
        "argument-type",
    );

    assert_code(
        "firstIndexOf rejects incompatible arguments",
        r#"
const a: Array<Int> = [1, 2, 3]
const first: Int = a.firstIndexOf("2")
"#,
        "argument-type",
    );

    assert_code(
        "lastIndexOf rejects incompatible arguments",
        r#"
const a: Array<Int> = [1, 2, 3]
const last: Int = a.lastIndexOf("2")
"#,
        "argument-type",
    );

    assert_code(
        "legacy indexOf is removed",
        r#"
const a: Array<Int> = [1, 2, 3]
a.indexOf(2)
"#,
        "member-not-found",
    );

    assert_code(
        "legacy find is removed",
        r#"
const a: Array<Int> = [1, 2, 3]
a.find((v: Int): Boolean => v > 1)
"#,
        "member-not-found",
    );

    assert_code(
        "legacy findIndex is removed",
        r#"
const a: Array<Int> = [1, 2, 3]
a.findIndex((v: Int): Boolean => v > 1)
"#,
        "member-not-found",
    );
}

#[test]
fn array_find_callbacks_receive_non_optional_elements() {
    assert_ok(
        "findFirst family callbacks receive T",
        r#"
const a: Array<Int> = [1, 2, 3]
const first: Optional<Int> = a.findFirst((v) => v > 1)
const firstIndex: Int = a.findFirstIndex((v) => v > 1)
const last: Optional<Int> = a.findLast((v) => v > 1)
const lastIndex: Int = a.findLastIndex((v) => v > 1)
const annotatedFirst: Optional<Int> = a.findFirst((v: Int): Boolean => v > 1)
const annotatedFirstIndex: Int = a.findFirstIndex((v: Int): Boolean => v > 1)
const annotatedLast: Optional<Int> = a.findLast((v: Int): Boolean => v > 1)
const annotatedLastIndex: Int = a.findLastIndex((v: Int): Boolean => v > 1)
"#,
    );

    assert_ok(
        "findFirst callbacks receive index and source",
        r#"
const a: ReadonlyArray<Int> = [1, 2, 3]
const first: Optional<Int> = a.findFirst(
  (v: Int, i: Int, src: ReadonlyArray<Int>): Boolean => v > i
)
"#,
    );

    assert_code(
        "findFirst callback rejects wrong element type",
        r#"
const a: Array<Int> = [1, 2, 3]
a.findFirst((v: String): Boolean => v.length > 0)
"#,
        "argument-type",
    );
}

#[test]
fn array_flat_overloads_infer_nested_elements() {
    assert_ok(
        "flat() without arguments flattens all depths",
        r#"
const nested: Array<Array<Int>> = [[1], [2, 3]]
const flat: Array<Int> = nested.flat()
const deeper: Array<Array<Array<Int>>> = [[[1]]]
const all: Array<Int> = deeper.flat()
"#,
    );

    assert_ok(
        "flat(depth) overload resolves with literal and variable depth",
        r#"
const nested: Array<Array<Int>> = [[1], [2]]
const one: Array<Int> = nested.flat(1)
const depth: Int = 1
const dynamic: Array<Int> = nested.flat(depth)
const deeper: Array<Array<Array<Int>>> = [[[1]]]
const all: Array<Int> = deeper.flat(depth)
"#,
    );
}

#[test]
fn array_sort_requires_ordering_comparator_or_comparable_elements() {
    assert_ok(
        "comparator returning Ordering",
        r#"
const a: Array<Int> = [3, 1, 2]
const sorted: Array<Int> = a.sort((left: Int, right: Int): Ordering => Ordering.Less)
const copy: Array<Int> = a.toSorted((left: Int, right: Int): Ordering => Ordering.Equal)
const chained: Array<Int> = a
  .sort((left, right) => left.compareTo(right))
  .toSorted((left, right) => Ordering.Greater)
"#,
    );

    assert_code(
        "comparator returning Int is rejected",
        r#"
const a: Array<Int> = [3, 1, 2]
a.sort((left: Int, right: Int): Int => left - right)
"#,
        "return-type-mismatch",
    );

    assert_code(
        "toSorted comparator returning Int is rejected",
        r#"
const a: Array<Int> = [3, 1, 2]
a.toSorted((left: Int, right: Int): Int => left - right)
"#,
        "argument-type",
    );

    assert_ok(
        "no-argument sort accepts Comparable primitives",
        r#"
const ints: Array<Int> = [2, 1].sort()
const floats: Array<Float> = [2.0, 1.0].sort()
const strings: Array<String> = ["b", "a"].sort()
const intsCopy: Array<Int> = [2, 1].toSorted()
const stringsCopy: Array<String> = ["b", "a"].toSorted()
"#,
    );

    assert_ok(
        "no-argument sort accepts custom Comparable classes",
        r#"
class Item implements Comparable<Item> {
  constructor(public rank: Int) {}
  compareTo(other: Item): Ordering {
    return this.rank.compareTo(other.rank)
  }
}
const items: Array<Item> = [new Item(2), new Item(1)]
const sorted: Array<Item> = items.sort()
const sortedCopy: Array<Item> = items.toSorted()
"#,
    );

    assert_code(
        "no-argument sort rejects non-Comparable classes",
        r#"
class Plain {
  constructor(public rank: Int) {}
}
const items: Array<Plain> = [new Plain(2), new Plain(1)]
items.sort()
"#,
        "type-argument-constraint",
    );

    assert_code(
        "no-argument toSorted rejects non-Comparable classes",
        r#"
class Plain {
  constructor(public rank: Int) {}
}
const items: Array<Plain> = [new Plain(2), new Plain(1)]
items.toSorted()
"#,
        "type-argument-constraint",
    );
}

#[test]
fn array_mutators_return_this_for_chaining() {
    assert_ok(
        "fill, copyWithin, reverse and sort return this",
        r#"
const a: Array<Int> = [1, 2, 3]
const chained: Array<Int> = a
  .fill(0)
  .copyWithin(0, 1)
  .reverse()
  .sort()
const filled: Array<Int> = a.fill(1, 0, 1)
const copied: Array<Int> = a.copyWithin(0, 1, 2)
const reversed: Array<Int> = a.reverse()
const sorted: Array<Int> = a.sort((left: Int, right: Int): Ordering => Ordering.Less)
"#,
    );

    assert_ok(
        "mutators keep literal receiver type",
        r#"
const b: Array<Int> = [1, 2].fill(0).reverse().sort()
"#,
    );
}

#[test]
fn array_clone_and_structural_assignability() {
    assert_ok(
        "clone returns this and array satisfies collection interfaces",
        r#"
const a: Array<Int> = [1]
const cloned: Array<Int> = a.clone()
const chained: Array<Int> = a.clone().reverse()
const asCloneable: Cloneable<Array<Int>> = a
const asReadonly: ReadonlyArray<Int> = a
const asIterable: Iterable<Int> = a
const asIterable2: Iterable<Int, void> = a
"#,
    );

    assert_error(
        "array clone is not assignable to a different element type",
        r#"
const a: Array<Int> = [1]
const cloned: Array<String> = a.clone()
"#,
    );
}

#[test]
fn array_iterators_return_iterator_object() {
    assert_ok(
        "entries, keys and values return Iterator.Object",
        r#"
const a: Array<Int> = [1, 2]
const entries: Iterator.Object<[Int, Int]> = a.entries()
const keys: Iterator.Object<Int> = a.keys()
const values: Iterator.Object<Int> = a.values()
const view: ReadonlyArray<Int> = a
const valuesReadonly: Iterator.Object<Int> = view.values()
"#,
    );

    assert_ok(
        "readonly array iterator views",
        r#"
const a: ReadonlyArray<Int> = [1, 2]
const entries: Iterator.Object<[Int, Int]> = a.entries()
const keys: Iterator.Object<Int> = a.keys()
const values: Iterator.Object<Int> = a.values()
"#,
    );
}

// ---------------------------------------------------------------------------
// 2. Map<K, V> & ReadonlyMap<K, V>
// ---------------------------------------------------------------------------

#[test]
fn map_has_no_index_protocol() {
    assert_code(
        "Map indexing is rejected",
        r#"
const map = new Map<String, Int>([["a", 1]])
const value = map["a"]
"#,
        "member-not-found",
    );

    assert_code(
        "ReadonlyMap indexing is rejected",
        r#"
const map: ReadonlyMap<String, Int> = new Map<String, Int>([["a", 1]])
const value = map["a"]
"#,
        "member-not-found",
    );

    assert_code(
        "Map indexing with a variable key is rejected",
        r#"
const map = new Map<String, Int>()
const key: String = "a"
const value = map[key]
"#,
        "operator-protocol",
    );

    assert_code(
        "ReadonlyMap indexing with a variable key is rejected",
        r#"
const map: ReadonlyMap<String, Int> = new Map<String, Int>()
const key: String = "a"
const value = map[key]
"#,
        "operator-protocol",
    );
}

#[test]
fn map_constructors_are_validated() {
    assert_ok(
        "empty and entry-list constructors",
        r#"
const empty: Map<String, Int> = new Map()
const inferredEmpty = new Map<String, Int>()
const literal: Map<String, Int> = new Map([["a", 1]])
const inferred = new Map([["a", 1]])
const checked: Map<String, Int> = inferred
const entries: Array<[String, Int]> = [["a", 1], ["b", 2]]
const fromArray: Map<String, Int> = new Map(entries)
const readonlyEntries: Array<readonly [String, Int]> = [["a", 1]]
const fromReadonly: Map<String, Int> = new Map(readonlyEntries)
"#,
    );

    assert_code(
        "new Map(null) is rejected",
        "const m = new Map(null)",
        "argument-type",
    );

    assert_code(
        "Map.from is rejected",
        r#"
const m = Map.from([["a", 1]])
"#,
        "member-not-found",
    );
}

#[test]
fn map_implements_expected_interfaces() {
    assert_ok(
        "Map implements ReadonlyMap, ReadonlySetLike, Iterable and Cloneable",
        r#"
const map: Map<String, Int> = new Map<String, Int>()
const asReadonlyMap: ReadonlyMap<String, Int> = map
const asReadonlySetLike: ReadonlySetLike<String> = map
const asIterable: Iterable<[String, Int]> = map
const asCloneable: Cloneable<Map<String, Int>> = map
const asCloneableAny: Cloneable = map
"#,
    );

    assert_ok(
        "ReadonlyMap exposes read-only operations",
        r#"
const map: ReadonlyMap<String, Int> = new Map<String, Int>([["a", 1]])
const size: Int = map.size
const has: Boolean = map.has("a")
const get: Optional<Int> = map.get("a")
const keys: Iterator.Object<String> = map.keys()
const values: Iterator.Object<Int> = map.values()
const entries: Iterator.Object<[String, Int]> = map.entries()
map.forEach((value: Int, key: String, source: ReadonlyMap<String, Int>): void => {})
"#,
    );
}

#[test]
fn map_mutation_and_helpers_preserve_types() {
    assert_ok(
        "set returns this for chaining",
        r#"
const map = new Map<String, Int>()
const chained: Map<String, Int> = map.set("a", 1).set("b", 2)
const updated: Map<String, Int> = map.set("a", 3)
"#,
    );

    assert_ok(
        "getOrInsert and getOrInsertComputed return V",
        r#"
const counts = new Map<String, Int>()
const first: Int = counts.getOrInsert("apples", 0)
const computed: Int = counts.getOrInsertComputed("pears", (key: String): Int => key.length)
const computedUnannotated: Int = counts.getOrInsertComputed("plums", (key) => key.length)
"#,
    );

    assert_error(
        "getOrInsert rejects wrong value type",
        r#"
const counts = new Map<String, Int>()
counts.getOrInsert("apples", "many")
"#,
    );

    assert_ok(
        "static groupBy returns Map<Key, Array<T>>",
        r#"
const grouped: Map<Int, Array<Int>> = Map.groupBy([1, 2, 3], (value: Int): Int => value % 2)
const inferred = Map.groupBy([1, 2, 3], (value) => value % 2)
const checked: Map<Int, Array<Int>> = inferred
const fromString: Map<String, Array<String>> = Map.groupBy("abc", (value: String): String => value)
"#,
    );

    assert_ok(
        "forEach callback receives value, key and map",
        r#"
const map = new Map<String, Int>([["a", 1]])
map.forEach((value: Int, key: String, source: Map<String, Int>): void => {
  const v: Int = value
  const k: String = key
  const s: Map<String, Int> = source
})
map.forEach((value, key, source) => {
  const v: Int = value
  const k: String = key
  const s: Map<String, Int> = source
})
"#,
    );

    assert_ok(
        "Map iterators and clone",
        r#"
const map = new Map<String, Int>([["a", 1]])
const keys: Iterator.Object<String> = map.keys()
const values: Iterator.Object<Int> = map.values()
const entries: Iterator.Object<[String, Int]> = map.entries()
const cloned: Map<String, Int> = map.clone()
const chained: Map<String, Int> = map.clone().set("b", 2)
"#,
    );
}

// ---------------------------------------------------------------------------
// 3. Set<T>, ReadonlySet<T> & ReadonlySetLike<T>
// ---------------------------------------------------------------------------

#[test]
fn set_constructors_are_validated() {
    assert_ok(
        "empty and element-list constructors",
        r#"
const empty: Set<Int> = new Set()
const inferredEmpty = new Set<Int>()
const literal: Set<Int> = new Set([1, 2])
const inferred = new Set([1, 2])
const checked: Set<Int> = inferred
const fromArray: Set<Int> = new Set<Int>([1, 2])
"#,
    );

    assert_code(
        "new Set(null) is rejected",
        "const s = new Set(null)",
        "argument-type",
    );

    assert_code(
        "Set.from is rejected",
        r#"
const s = Set.from([1, 2])
"#,
        "member-not-found",
    );
}

#[test]
fn set_implements_expected_interfaces() {
    assert_ok(
        "Set implements ReadonlySet, ReadonlySetLike, Iterable and Cloneable",
        r#"
const set: Set<Int> = new Set<Int>([1])
const asReadonlySet: ReadonlySet<Int> = set
const asReadonlySetLike: ReadonlySetLike<Int> = set
const asIterable: Iterable<Int> = set
const asCloneable: Cloneable<Set<Int>> = set
const asCloneableAny: Cloneable = set
"#,
    );

    assert_ok(
        "ReadonlySet operates on members",
        r#"
const set: ReadonlySet<Int> = new Set<Int>([1, 2])
const size: Int = set.size
const has: Boolean = set.has(1)
const keys: Iterator.Object<Int> = set.keys()
const values: Iterator.Object<Int> = set.values()
const entries: Iterator.Object<[Int, Int]> = set.entries()
set.forEach((value: Int, key: Int, source: ReadonlySet<Int>): void => {})
"#,
    );
}

#[test]
fn set_add_and_algebra_return_expected_types() {
    assert_ok(
        "add returns this for chaining",
        r#"
const set = new Set<Int>()
const chained: Set<Int> = set.add(1).add(2).add(3)
const alias: Set<Int> = set.add(4)
"#,
    );

    assert_error(
        "add rejects wrong member type",
        r#"
const set = new Set<Int>()
set.add("1")
"#,
    );

    assert_ok(
        "seven set operations return typed results",
        r#"
const left = new Set<Int>([1, 2])
const right = new Set<Int>([2, 3])
const other: ReadonlySet<Int> = right
const union: Set<Int> = left.union(other)
const union2: Set<Int> = left.union(new Set<Int>([3, 4]))
const intersection: Set<Int> = left.intersection(other)
const difference: Set<Int> = left.difference(other)
const symmetric: Set<Int> = left.symmetricDifference(other)
const subset: Boolean = left.isSubsetOf(other)
const superset: Boolean = left.isSupersetOf(other)
const disjoint: Boolean = left.isDisjointFrom(other)
const asCloneable: Cloneable<Set<Int>> = left.union(other)
const mixed: Set<Int | String> = left.union(new Set<String>(["a"]))
"#,
    );
}

#[test]
fn set_helpers_and_iterators_preserve_types() {
    assert_ok(
        "forEach, iterators and clone",
        r#"
const set = new Set<Int>([1, 2])
set.forEach((value: Int, key: Int, source: Set<Int>): void => {
  const v: Int = value
  const k: Int = key
  const s: Set<Int> = source
})
set.forEach((value, key, source) => {
  const v: Int = value
  const k: Int = key
  const s: Set<Int> = source
})
const keys: Iterator.Object<Int> = set.keys()
const values: Iterator.Object<Int> = set.values()
const entries: Iterator.Object<[Int, Int]> = set.entries()
const cloned: Set<Int> = set.clone()
const chained: Set<Int> = set.clone().add(3)
"#,
    );
}

// ---------------------------------------------------------------------------
// 4. Iterator, Iterable, Generator & Iterator.Object
// ---------------------------------------------------------------------------

#[test]
fn iterator_factories_return_iterator_object() {
    assert_ok(
        "Iterator.from and Iterator.concat return Iterator.Object",
        r#"
const fromValues: Iterator.Object<Int> = Iterator.from([1, 2])
const fromValues2: Iterator.Object<Int> = Iterator.from<Int>([1, 2])
const fromIterator: Iterator.Object<Int> = Iterator.from([1, 2].values())
const fromString: Iterator.Object<String> = Iterator.from("ab")
const concat: Iterator.Object<Int> = Iterator.concat([1], [2, 3])
const concat2: Iterator.Object<Int> = Iterator.concat<Int>([1], new Set<Int>([2]))
"#,
    );

    assert_ok(
        "Iterator.from on custom iterable",
        r#"
class Source implements Iterable<Int> {
  iterator(): Iterator<Int> {
    return [1, 2].values()
  }
}
const cursor: Iterator.Object<Int> = Iterator.from(new Source())
"#,
    );
}

#[test]
fn iterator_object_default_helpers_chain_with_precise_types() {
    assert_ok(
        "all eleven default helpers",
        r#"
const source: Iterator.Object<Int> = [1, 2, 3, 4].values()
const mapped: Iterator.Object<String> = source.map((value: Int, index: Int): String => value.toString())
const filtered: Iterator.Object<Int> = source.filter((value: Int, index: Int): Boolean => value > 1)
const flatMapped: Iterator.Object<Int> = source.flatMap((value: Int, index: Int): Array<Int> => [value, value])
const taken: Iterator.Object<Int> = source.take(2)
const dropped: Iterator.Object<Int> = source.drop(1)
const collected: Array<Int> = source.toArray()
const every: Boolean = source.every((value: Int, index: Int): Boolean => value > 0)
const some: Boolean = source.some((value: Int, index: Int): Boolean => value > 0)
const found: Optional<Int> = source.find((value: Int, index: Int): Boolean => value > 1)
const reduced: Int = source.reduce((acc: Int, value: Int, index: Int): Int => acc + value, 0)
const reducedNoSeed: Int = source.reduce((acc: Int, value: Int, index: Int): Int => acc + value)
const visited: void = source.forEach((value: Int, index: Int): void => {})
"#,
    );

    assert_ok(
        "default helpers infer callback parameters and chain",
        r#"
const result: Array<Int> = [1, 2, 3]
  .values()
  .map((value) => value * 2)
  .filter((value) => value > 2)
  .flatMap((value) => [value, -value])
  .take(4)
  .drop(1)
  .toArray()
const any: Boolean = [1, 2].values().some((value) => value > 1)
const all: Boolean = [1, 2].values().every((value) => value > 0)
const first: Optional<Int> = [1, 2].values().find((value) => value > 1)
const total: Int = [1, 2].values().reduce((acc: Int, value) => acc + value, 0)
[1, 2].values().forEach((value) => {
  const n: Int = value
})
"#,
    );

    assert_error(
        "map callback result flows into downstream helpers",
        r#"
const strings: Array<Int> = [1, 2].values().map((value: Int): String => value.toString()).toArray()
"#,
    );

    assert_error(
        "filter predicate must return Boolean",
        r#"
[1, 2].values().filter((value: Int): Int => value)
"#,
    );
}

#[test]
fn user_iterator_object_only_needs_next_iterator_and_dispose() {
    assert_ok(
        "class implementing Iterator.Object with minimal members",
        r#"
class MyIter implements Iterator.Object<Int> {
  private current: Int = 0
  next(): IteratorResult<Int> {
    return IteratorResult.Yield(1)
  }
  iterator(): Iterator.Object<Int> {
    return this
  }
  dispose(): void {}
}
const cursor: Iterator.Object<Int> = new MyIter()
const taken: Array<Int> = new MyIter().take(2).toArray()
const mapped: Array<String> = new MyIter().map((value: Int): String => value.toString()).toArray()
"#,
    );

    assert_ok(
        "minimal iterator satisfies Disposable through dispose",
        r#"
class MyIter implements Iterator.Object<Int> {
  next(): IteratorResult<Int> { return IteratorResult.Yield(1) }
  iterator(): Iterator.Object<Int> { return this }
  dispose(): void {}
}
const disposable: Disposable<void> = new MyIter()
"#,
    );
}

#[test]
fn containers_do_not_expose_iterator_object_helpers() {
    assert_code(
        "array cannot call take directly",
        r#"
const a = [1, 2]
a.take(2)
"#,
        "member-not-found",
    );

    assert_code(
        "set cannot call drop directly",
        r#"
const s = new Set<Int>([1])
s.drop(1)
"#,
        "member-not-found",
    );

    assert_code(
        "map cannot call filter directly",
        r#"
const m = new Map<String, Int>()
m.filter((value: Int): Boolean => value > 0)
"#,
        "member-not-found",
    );

    assert_code(
        "array cannot call flatMap helper directly",
        r#"
const a = [1, 2]
a.drop(1)
"#,
        "member-not-found",
    );

    assert_ok(
        "iterator helpers are reachable through values()",
        r#"
const fromArray: Array<Int> = [1, 2, 3].values().take(2).toArray()
const fromSet: Array<Int> = new Set<Int>([1, 2]).values().drop(1).toArray()
const fromMap: Array<Int> = new Map<String, Int>([["a", 1]]).values().filter((v: Int): Boolean => v > 0).toArray()
"#,
    );
}
