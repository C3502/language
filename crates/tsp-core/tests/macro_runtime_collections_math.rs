use tsp::ast::*;

fn messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn expand_ok(source: &str) -> SourceFile {
    tsp::expand(source).unwrap_or_else(|diagnostics| panic!("{}", messages(&diagnostics)))
}

fn class_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn array_operations_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Array } from "std/collections"
import { Ordering } from "std/operator"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const fromValues: Array<Int> = Array.from([1, 2, 3], (value: Int, index: Int) => value * 10 + index)
  const mapped: Array<Int> = fromValues.map((value: Int) => value + 1)
  const filtered: Array<Int> = mapped.filter((value: Int) => value % 2 === 0)
  const flatMapped: Array<Int> = [1, 2].flatMap((value: Int) => [value, value * 10])
  const nested: Array<Array<Array<Int>>> = [[[1], [2]], [[3]]]
  const shallow: Array<Int> = nested.flat(1)
  const deep: Array<Int> = nested.flat()

  const working: Array<Int> = [1, 2, 3]
  const pushed: Int = working.push(4)
  const popped = working.pop()
  const shifted = working.shift()
  const unshifted: Int = working.unshift(0)
  const joined: String = working.join("-")
  const sliced: Array<Int> = working.slice(1, 3)
  const splicedOut: Array<Int> = working.splice(1, 2, 9)
  const concatenated: Array<Int> = working.concat([7, 8], 10)
  working.reverse()
  working.fill(5, 1, 2)
  working.copyWithin(1, 0, 1)

  const cloned: Array<Int> = working.clone()
  cloned.push(99)
  const atValue = working.at(-1)

  const searches: Array<Int> = [1, 2, 1, 3]
  const nanValues: Array<Float> = [Float.getNaN(), 1.0]
  const numbers: Array<Int> = [5, 8, 9, 10]
  const visited: Array<Int> = []
  numbers.forEach((value: Int) => { visited.push(value) })

  const naturalNumbers = [3, 1, 2]
  naturalNumbers.sort()
  const naturalStrings = ["b", "a", "c"]
  naturalStrings.sort()
  const sortedDescending = [1, 3, 2]
  sortedDescending.sort((left: Int, right: Int) => left > right ? Ordering.Less : left < right ? Ordering.Greater : Ordering.Equal)

  const entries = [10, 20].entries().toArray()
  const keys = [10, 20].keys().toArray()
  const values = [10, 20].values().toArray()

  const results: Array<Boolean> = [
    fromValues.length === 3,
    fromValues[0] === 10,
    fromValues[2] === 32,
    mapped[1] === 22,
    filtered.length === 1,
    filtered[0] === 22,
    flatMapped.join(",") === "1,10,2,20",
    shallow.length === 3,
    deep.join(",") === "1,2,3",
    pushed === 4,
    popped === 4,
    shifted === 1,
    unshifted === 3,
    joined === "0-2-3",
    sliced.join(",") === "2,3",
    splicedOut.join(",") === "2,3",
    concatenated.join(",") === "0,9,7,8,10",
    working[0] === 9,
    working[1] === 9,
    working.length === 2,
    cloned.length === 3,
    atValue === 9,
    searches.includes(2),
    searches.firstIndexOf(1, 1) === 2,
    searches.lastIndexOf(1) === 2,
    nanValues.includes(Float.getNaN()),
    numbers.findFirst((value: Int) => value > 6) === 8,
    numbers.findFirstIndex((value: Int) => value > 6) === 1,
    numbers.findLast((value: Int) => value > 6) === 10,
    numbers.findLastIndex((value: Int) => value > 6) === 3,
    [2, 4].every((value: Int) => value % 2 === 0),
    [1, 4].some((value: Int) => value % 2 === 0),
    visited.length === 4,
    visited[3] === 10,
    [1, 2, 3, 4].reduce((acc: Int, value: Int) => acc + value) === 10,
    [1, 2, 3].reduce((acc: Int, value: Int) => acc * 10 + value, 0) === 123,
    ["a", "b", "c"].reduceRight((acc: String, value: String) => acc + value, "") === "cba",
    naturalNumbers[0] === 1,
    naturalNumbers[2] === 3,
    naturalStrings[0] === "a",
    naturalStrings[2] === "c",
    sortedDescending[0] === 3,
    sortedDescending[2] === 1,
    [3, 1, 2].toSorted((left: Int, right: Int) => left < right ? Ordering.Less : left > right ? Ordering.Greater : Ordering.Equal).join(",") === "1,2,3",
    [3, 1, 2].toReversed().join(",") === "2,1,3",
    [3, 1, 2].toSpliced(1, 1, 9).join(",") === "3,9,2",
    [3, 1, 2].with(-1, 8).join(",") === "3,1,8",
    entries.length === 2,
    entries[1][0] === 1,
    entries[1][1] === 20,
    keys.join(",") === "0,1",
    values.join(",") === "10,20"
  ]
  const ok: Boolean = results.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "ArrayVerified" : "ArrayBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["ArrayVerified"]);
}

#[test]
fn map_operations_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Iterator, Map } from "std/collections"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const map: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]])
  const chained: Map<String, Int> = map.set("c", 3).set("a", 10)
  const existing: Int = map.getOrInsert("b", 99)
  const inserted: Int = map.getOrInsert("d", 4)
  const computed: Int = map.getOrInsertComputed("e", (key: String) => key.length + 10)
  const computedExisting: Int = map.getOrInsertComputed("a", (key: String) => 0)
  const grouped: Map<Int, Array<Int>> = Map.groupBy([1, 2, 3, 4], (value: Int) => value % 2)
  const visited: Array<String> = []
  map.forEach((value: Int, key: String, source: Map<String, Int>) => {
    visited.push(key + ":" + value.toString())
  })
  const copied: Map<String, Int> = map.clone()
  copied.set("z", 99)
  const temp = new Map<String, Int>([["x", 1], ["y", 2]])
  const deleted: Boolean = temp.delete("x")
  const deletedAgain: Boolean = temp.delete("x")
  const tempSize: Int = temp.size
  temp.clear()
  const clearedSize: Int = temp.size

  const checks: Array<Boolean> = [
    chained === map,
    map.size === 5,
    map.get("a") === 10,
    map.has("b"),
    map.get("missing") === undefined,
    existing === 2,
    inserted === 4,
    computed === 11,
    computedExisting === 10,
    grouped.has(0),
    grouped.has(1),
    grouped.get(0)?.join(",") === "2,4",
    grouped.get(1)?.join(",") === "1,3",
    visited.length === 5,
    visited[0] === "a:10",
    visited[1] === "b:2",
    visited[2] === "c:3",
    visited[3] === "d:4",
    visited[4] === "e:11",
    copied.get("z") === 99,
    !map.has("z"),
    map.keys().toArray().join(",") === "a,b,c,d,e",
    map.values().toArray().join(",") === "10,2,3,4,11",
    map.entries().toArray().length === 5,
    map.entries().toArray()[2][0] === "c",
    Iterator.from(map.iterator()).toArray().length === 5,
    deleted,
    !deletedAgain,
    tempSize === 1,
    clearedSize === 0
  ]
  const ok: Boolean = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "MapVerified" : "MapBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["MapVerified"]);
}

#[test]
fn set_operations_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Iterator, Set } from "std/collections"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const base: Set<Int> = new Set<Int>([1, 2, 2, 3])
  const chained: Set<Int> = base.add(4).add(4)
  const left: Set<Int> = new Set<Int>([1, 2, 3])
  const right: Set<Int> = new Set<Int>([2, 3, 4])
  const union: Set<Int> = left.union(right)
  const intersection: Set<Int> = left.intersection(right)
  const difference: Set<Int> = left.difference(right)
  const symmetric: Set<Int> = left.symmetricDifference(right)
  const visited: Array<Int> = []
  left.forEach((value: Int, key: Int, source: Set<Int>) => {
    visited.push(value + key)
  })
  const copied: Set<Int> = left.clone()
  copied.add(9)
  const temp = new Set<Int>([7, 8])
  const deleted: Boolean = temp.delete(7)
  const deletedAgain: Boolean = temp.delete(7)
  const tempSize: Int = temp.size
  temp.clear()

  const checks: Array<Boolean> = [
    base.size === 4,
    chained === base,
    base.has(4),
    left.isSubsetOf(right) === false,
    new Set<Int>([1, 2]).isSubsetOf(left),
    left.isSupersetOf(new Set<Int>([1, 2])),
    left.isDisjointFrom(new Set<Int>([9])),
    !left.isDisjointFrom(right),
    union.values().toArray().join(",") === "1,2,3,4",
    intersection.values().toArray().join(",") === "2,3",
    difference.values().toArray().join(",") === "1",
    symmetric.values().toArray().join(",") === "1,4",
    visited.length === 3,
    visited[0] === 2,
    visited[1] === 4,
    visited[2] === 6,
    left.has(9) === false,
    copied.has(9),
    copied.size === 4,
    left.keys().toArray().join(",") === "1,2,3",
    left.values().toArray().join(",") === "1,2,3",
    left.entries().toArray().length === 3,
    left.entries().toArray()[0][0] === 1,
    left.entries().toArray()[0][1] === 1,
    Iterator.from(left.iterator()).toArray().join(",") === "1,2,3",
    deleted,
    !deletedAgain,
    tempSize === 1,
    temp.size === 0
  ]
  const ok: Boolean = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "SetVerified" : "SetBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["SetVerified"]);
}

#[test]
fn iterator_helpers_and_for_of_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Iterator, IteratorResult, Map, Set } from "std/collections"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const chained: Array<Int> = Iterator.from([1, 2, 3, 4])
    .map((value: Int, index: Int) => value * 10 + index)
    .filter((value: Int) => value % 2 === 0)
    .take(2)
    .drop(1)
    .toArray()
  const flatMapped: Array<Int> = Iterator.from([1, 2])
    .flatMap((value: Int) => [value, -value])
    .toArray()
  const concatenated: Array<Int> = Iterator.concat([1, 2], new Set<Int>([3, 4])).toArray()
  const fromString: Array<String> = Iterator.from("ab").toArray()

  const cursor: Iterator.Object<Int> = Iterator.from([7, 8])
  const first: IteratorResult<Int> = cursor.next()
  const second: IteratorResult<Int> = cursor.next()
  const done: IteratorResult<Int> = cursor.next()
  const firstOk: Boolean = match (first) {
    IteratorResult.Yield(value) => value === 7,
    IteratorResult.Done(_) => false
  }
  const secondOk: Boolean = match (second) {
    IteratorResult.Yield(value) => value === 8,
    IteratorResult.Done(_) => false
  }
  const doneOk: Boolean = match (done) {
    IteratorResult.Yield(_) => false,
    IteratorResult.Done(_) => true
  }

  const selfCursor: Iterator.Object<Int> = Iterator.from([4, 5])
  const rawIterator: Iterator<Int> = selfCursor.iterator()
  const selfStep: IteratorResult<Int> = rawIterator.next()
  const selfOk: Boolean = match (selfStep) {
    IteratorResult.Yield(value) => value === 4,
    IteratorResult.Done(_) => false
  }
  const selfRest: Array<Int> = selfCursor.toArray()

  const disposable: Iterator.Object<Int> = Iterator.from([1, 2, 3])
  disposable.dispose()
  const disposedValues: Array<Int> = disposable.toArray()

  const visited: Array<Int> = []
  Iterator.from([1, 2, 3]).forEach((value: Int, index: Int) => {
    visited.push(value + index)
  })

  let arraySum: Int = 0
  for (const value of [1, 2, 3]) {
    arraySum += value
  }
  let text: String = ""
  for (const character of "ab") {
    text = text + character
  }
  const loopMap: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]])
  let mapSum: Int = 0
  for (const entry of loopMap) {
    mapSum += entry[1]
  }
  const loopSet: Set<Int> = new Set<Int>([4, 5])
  let setSum: Int = 0
  for (const value of loopSet) {
    setSum += value
  }
  let iteratorSum: Int = 0
  for (const value of Iterator.from([6, 7])) {
    iteratorSum += value
  }
  const early: Iterator.Object<Int> = Iterator.from([1, 2, 3])
  let earlySum: Int = 0
  for (const value of early) {
    if (value > 1) {
      break
    }
    earlySum += value
  }
  const disposedByLoop: Array<Int> = early.toArray()

  const checks: Array<Boolean> = [
    chained.length === 1,
    chained[0] === 32,
    flatMapped.join(",") === "1,-1,2,-2",
    concatenated.join(",") === "1,2,3,4",
    fromString.join("-") === "a-b",
    firstOk,
    secondOk,
    doneOk,
    selfOk,
    selfRest.join(",") === "5",
    disposedValues.length === 0,
    visited.length === 3,
    visited[0] === 1,
    visited[1] === 3,
    visited[2] === 5,
    Iterator.from([1, 2, 3]).reduce((acc: Int, value: Int) => acc + value) === 6,
    Iterator.from([1, 2, 3]).reduce((acc: Int, value: Int) => acc + value, 10) === 16,
    Iterator.from([]).reduce((acc: Int, value: Int) => acc + value, 7) === 7,
    Iterator.from([1, 2]).every((value: Int) => value > 0),
    Iterator.from([1, 2]).some((value: Int) => value === 2),
    Iterator.from([1, 2, 3]).find((value: Int) => value > 1) === 2,
    arraySum === 6,
    text === "ab",
    mapSum === 3,
    setSum === 9,
    iteratorSum === 13,
    earlySum === 1,
    disposedByLoop.length === 0
  ]
  const ok: Boolean = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "IteratorVerified" : "IteratorBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["IteratorVerified"]);
}

#[test]
fn math_functions_work_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { absolute, clamp, random } from "std/math"
import * as math from "std/math"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const close = (left: Float, right: Float): Boolean => math.absolute(left - right) < 1.0e-12
  const absInt: Int = math.absolute(-5)
  const absFloat: Float = math.absolute(-2.5)
  const signInt: Int = math.sign(-3)
  const signFloat: Float = math.sign(-2.5)
  const minInt: Int = math.minimum(3, 1, 2)
  const minFloat: Float = math.minimum(3.0, 1.5, 2.0)
  const maxInt: Int = math.maximum(3, 1, 2)
  const maxFloat: Float = math.maximum(3.0, 1.5, 2.0)
  const clampInt: Int = math.clamp(10, 0, 5)
  const clampFloat: Float = math.clamp(-1.5, 0.0, 5.0)
  const randomFloat: Float = random()
  const randomInt: Int = random(5, 5)
  const randomRange: Int = random(-2, 2)

  const checks: Array<Boolean> = [
    close(math.getEulerNumber(), 2.718281828459045),
    close(math.getPi(), 3.141592653589793),
    close(math.getNaturalLogarithmOf2(), 0.6931471805599453),
    close(math.getNaturalLogarithmOf10(), 2.302585092994046),
    close(math.getLogarithm2OfE(), 1.4426950408889634),
    close(math.getLogarithm10OfE(), 0.4342944819032518),
    close(math.getSquareRootOf2(), 1.4142135623730951),
    close(math.getSquareRootOfHalf(), 0.7071067811865476),
    absolute(-4) === 4,
    absInt === 5,
    close(absFloat, 2.5),
    signInt === -1,
    close(signFloat, -1.0),
    minInt === 1,
    close(minFloat, 1.5),
    maxInt === 3,
    close(maxFloat, 3.0),
    clampInt === 5,
    close(clampFloat, 0.0),
    close(clamp(1.5, 0.0, 2.0), 1.5),
    math.ceiling(1.2) === 2.0,
    math.floor(1.8) === 1.0,
    math.round(1.5) === 2.0,
    math.round(-1.5) === -1.0,
    math.truncate(-1.9) === -1.0,
    math.power(2.0, -3.0) === 0.125,
    math.power(Float.getNaN(), 0.0) === 1.0,
    math.squareRoot(9.0) === 3.0,
    math.cubeRoot(-8.0) === -2.0,
    math.hypotenuse(3.0, 4.0) === 5.0,
    math.hypotenuse() === 0.0,
    math.sumPrecise([1.0e20, 1.0, -1.0e20]) === 1.0,
    math.exponential(0.0) === 1.0,
    math.exponentialMinusOne(0.0) === 0.0,
    math.naturalLogarithm(1.0) === 0.0,
    math.naturalLogarithmOnePlus(0.0) === 0.0,
    math.logarithm2(8.0) === 3.0,
    math.logarithm10(100.0) === 2.0,
    math.sine(0.0) === 0.0,
    math.cosine(0.0) === 1.0,
    math.tangent(0.0) === 0.0,
    math.arcSine(0.0) === 0.0,
    math.arcCosine(1.0) === 0.0,
    math.arcTangent(0.0) === 0.0,
    close(math.arcTangent2(1.0, 0.0), math.getPi() / 2.0),
    math.hyperbolicSine(0.0) === 0.0,
    math.hyperbolicCosine(0.0) === 1.0,
    math.hyperbolicTangent(0.0) === 0.0,
    math.inverseHyperbolicSine(0.0) === 0.0,
    math.inverseHyperbolicCosine(1.0) === 0.0,
    math.inverseHyperbolicTangent(0.0) === 0.0,
    randomFloat >= 0.0 && randomFloat < 1.0,
    randomInt === 5,
    randomRange >= -2 && randomRange <= 2
  ]
  const ok: Boolean = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "MathVerified" : "MathBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["MathVerified"]);
}

#[test]
fn namespace_imports_bind_collections_and_math() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import * as collections from "std/collections"
import * as math from "std/math"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const table: collections.Map<String, Int> = new collections.Map<String, Int>([["a", 1]])
  const grouped: collections.Map<Int, collections.Array<Int>> = collections.Map.groupBy([1, 2, 3], (value: Int) => value % 2)
  const values: collections.Array<Int> = collections.Array.from([1, 2], (value: Int) => value + 1)
  const lookups: collections.Set<Int> = new collections.Set<Int>([1, 2])
  const cursor: collections.Iterator.Object<Int> = collections.Iterator.from([1, 2])
  const pi: Float = math.getPi()
  const checks: collections.Array<Boolean> = [
    table.get("a") === 1,
    grouped.get(0)?.join(",") === "2",
    values.join(",") === "2,3",
    lookups.has(2),
    cursor.toArray().join(",") === "1,2",
    math.absolute(pi - 3.141592653589793) < 1.0e-12,
    collections.Array.from("ab").join("-") === "a-b"
  ]
  const ok: Boolean = checks.every((value: Boolean) => value)
  return ClassDeclaration.create(Identifier.create(ok ? "NamespaceVerified" : "NamespaceBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["NamespaceVerified"]);
}

fn assert_trap(body: &str, expected: &str) {
    let source = format!(
        r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ ClassDeclaration, Identifier }} from "std/ast"
import {{ Array, Iterator, Map, Set }} from "std/collections"
import {{ Ordering }} from "std/operator"
import {{ absolute, clamp, random }} from "std/math"

macro Check(node: ClassDeclaration): ClassDeclaration {{
{body}
  return ClassDeclaration.create(Identifier.create("Never"), [])
}}

@Check
class Subject {{}}
"#
    );
    let diagnostics = tsp::expand(&source).expect_err(expected);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("macro-execution")
                && diagnostic.message.contains(expected)
        }),
        "expected macro-execution containing {expected:?}, got {diagnostics:#?}"
    );
}

#[test]
fn collections_and_math_illegal_arguments_trap() {
    assert_trap("  const value: Int = [1, 2].flat(-1)", "Array.flat depth");
    assert_trap(
        "  const empty: Array<Int> = []\n  const value: Int = empty.reduce((acc: Int, item: Int) => acc + item)",
        "Array.reduce",
    );
    assert_trap(
        "  const empty: Array<Int> = []\n  const value: Int = empty.reduceRight((acc: Int, item: Int) => acc + item)",
        "Array.reduceRight",
    );
    assert_trap(
        "  const values: Array<Int> = [3, 1, 2]\n  values.sort((left: Int, right: Int) => Ordering.Unordered)",
        "Ordering.Unordered",
    );
    assert_trap(
        "  const value: Array<Int> = Iterator.from([1, 2]).take(-1).toArray()",
        "Iterator.take limit",
    );
    assert_trap(
        "  const value: Array<Int> = Iterator.from([1, 2]).drop(-1).toArray()",
        "Iterator.drop limit",
    );
    assert_trap(
        "  const value: Int = Iterator.from([] as Array<Int>).reduce((acc: Int, item: Int) => acc + item)",
        "Iterator.reduce",
    );
    assert_trap(
        "  const value: Int = absolute(Int.getMinValue())",
        "Int absolute",
    );
    assert_trap(
        "  const value: Int = clamp(5, 10, 0)",
        "clamp requires minimum",
    );
    assert_trap(
        "  const value: Float = clamp(5.0, 10.0, 0.0)",
        "clamp requires minimum",
    );
    assert_trap(
        "  const value: Int = random(5, 1)",
        "random requires minimum",
    );
}
