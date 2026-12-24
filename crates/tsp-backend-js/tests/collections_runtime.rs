use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_backend_js::emit_module;

fn run_node(javascript: &str) -> Option<std::process::Output> {
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!(
        "tsp-collections-runtime-{}-{unique}-{sequence}.mjs",
        std::process::id(),
    ));
    std::fs::write(&file, javascript).expect("should write the generated module");
    let output = Command::new("node").arg(&file).output();
    let _ = std::fs::remove_file(&file);

    let output = match output {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os("TSP_REQUIRE_NODE").is_some() {
                panic!("node was not found, but TSP_REQUIRE_NODE is set");
            }
            eprintln!("skipping node integration assertion: node was not found");
            return None;
        }
        Err(error) => panic!("failed to run node: {error}"),
    };

    Some(output)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn emit(source: &str) -> String {
    emit_module(source, std::path::Path::new("collections-test.tsp")).unwrap_or_else(
        |diagnostics| {
            panic!("emission failed for source:\n{source}\ndiagnostics: {diagnostics:#?}")
        },
    )
}

fn run_tsh(source: &str) -> String {
    emit(&format!(
        "import {{ Console }} from \"std/process\"\n\n{source}"
    ))
}

fn assert_node_stdout(javascript: &str, expected: &str) {
    let Some(output) = run_node(javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "node exited with {}\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
        output.status,
    );
    assert_eq!(normalize(&stdout), normalize(expected));
}

fn assert_run(source: &str, expected: &str) {
    let javascript = run_tsh(source);
    assert_node_stdout(&javascript, expected);
}

fn assert_trap_run(source: &str) {
    let javascript = run_tsh(source);
    let Some(output) = run_node(&javascript) else {
        return;
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected a Trap but node succeeded\nstdout:\n{stdout}\nstderr:\n{stderr}\njavascript:\n{javascript}",
    );
    assert!(
        stderr.contains("Trap"),
        "expected a Trap on stderr, got:\n{stderr}\njavascript:\n{javascript}",
    );
}

#[test]
fn runs_array_search_flatten_sort_and_clone_semantics() {
    assert_run(
        r#"
import { Array, Iterator } from "std/collections"
import type { Comparable, Equatable, Ordering } from "std/operator"

class Token implements Equatable<Token> {
  constructor(public id: Int) {}
  equals(other: Token): Boolean { return this.id == other.id }
}

class Ranked implements Comparable<Ranked> {
  constructor(public rank: Int) {}
  compareTo(other: Ranked): Ordering { return this.rank.compareTo(other.rank) }
  equals(other: Ranked): Boolean { return this.rank == other.rank }
}

const tokens: Array<Token> = [new Token(1), new Token(2), new Token(1)]
Console.info(
  tokens.firstIndexOf(new Token(1)).toString() + ":" +
  tokens.firstIndexOf(new Token(1), 1).toString() + ":" +
  tokens.lastIndexOf(new Token(1)).toString() + ":" +
  tokens.lastIndexOf(new Token(1), 1).toString() + ":" +
  tokens.includes(new Token(2)).toString()
)

const nan: Float = Float.getNaN()
const floats: Array<Float> = [nan, 1.0]
Console.info(
  floats.includes(nan).toString() + ":" +
  floats.firstIndexOf(nan).toString() + ":" +
  [1.0, 2.0].includes(nan).toString()
)

const data = [1, 2, 3, 4]
const first = data.findFirst((value: Int, index: Int) => value + index > 4)
const last = data.findLast((value: Int, index: Int) => value + index > 4)
Console.info(
  (first ?? -1).toString() + ":" +
  data.findFirstIndex((value: Int, index: Int) => value + index > 4).toString() + ":" +
  (last ?? -1).toString() + ":" +
  data.findLastIndex((value: Int, index: Int) => value + index > 4).toString()
)

Console.info(
  [[1, [2, 3]], [4]].flat().length.toString() + ":" +
  [[1, [2, 3]], [4]].flat(0).length.toString() + ":" +
  [[1, [2, 3]], [4]].flat(1).length.toString()
)

const numbers = [10, 2, 1]
numbers.sort()
const words = ["b", "a", "c"]
words.sort()
const ascending = [3, 1, 2].toSorted((left: Int, right: Int) => left.compareTo(right))
const descending = [1, 3, 2].toSorted((left: Int, right: Int) => right.compareTo(left))
Console.info(
  numbers.join(",") + "|" + words.join(",") + "|" +
  ascending.join(",") + "|" + descending.join(",")
)

const ranked: Array<Ranked> = [new Ranked(3), new Ranked(1), new Ranked(2)]
ranked.sort()
Console.info(ranked.map((item: Ranked) => item.rank).join(","))

const chainSource = [3, 1, 2]
const returned = chainSource.fill(0, 1, 2).reverse().sort()
returned.push(99)
Console.info(chainSource.join(","))

const clonedSource = [1, 2]
const cloned = clonedSource.clone()
cloned.push(3)
Console.info(clonedSource.join(",") + "|" + cloned.join(","))

const view = [7, 8]
const entries = view.entries().toArray()
const entryKeys = view.entries().map((entry: [Int, Int]) => entry[0] + 1).toArray()
const keys = view.keys().map((index: Int) => index * 2).toArray()
const values = view.values().filter((value: Int) => value > 7).toArray()
Console.info(
  entries[0][0].toString() + ":" + entries[1][1].toString() + ":" +
  entryKeys.join(",") + "|" + keys.join(",") + "|" + values.join(",")
)
Console.info(
  (view.at(5) ?? -1).toString() + ":" + (view.at(-1) ?? -1).toString()
)
const viewCursor = view.values()
Console.info((viewCursor instanceof Iterator).toString())

const reduced = [1, 2, 3].reduce((acc: String, value: Int, index: Int) => acc + value.toString() + index.toString(), "0")
const reducedRight = [1, 2, 3].reduceRight((acc: String, value: Int, index: Int) => acc + value.toString() + index.toString(), "0")
Console.info(reduced + ":" + reducedRight)

const within = [1, 2, 3, 4, 5]
const withinReturned = within.copyWithin(0, 3)
withinReturned.push(6)
Console.info(within.join(","))
"#,
        "0:2:2:0:true\ntrue:-1:false\n3:2:4:3\n4:2:3\n1,2,10|a,b,c|1,2,3|3,2,1\n1,2,3\n0,2,3,99\n1,2|1,2,3\n0:8:1,2|0,2|8\n-1:8\ntrue\n0102132:0322110\n4,5,3,4,5,6\n",
    );
}

#[test]
fn runs_array_from_sync_and_async_overloads() {
    assert_run(
        r#"
import { Array, IteratorResult } from "std/collections"
import { Promise } from "std/async"
import { Error } from "std"

class Indexed implements Array.IndexedSource<Int> {
  length: Int = 3
  get(index: Int): Int { return index * 2 }
}

async function* produce(): Generator<Int, void, Promise<IteratorResult<Int, void>>> {
  yield 4
  yield 5
}

async function main(): Promise<void, Error> {
  const p1: Promise<Int, Error> = Promise.resolve(1)
  const p2: Promise<Int, Error> = Promise.resolve(2)
  const copied: Array<Promise<Int, Error>> = Array.from([p1, p2])
  const first = copied[0]
  const resolved = first === undefined ? -1 : await first
  Console.info(copied.length.toString() + ":" + resolved.toString())

  const syncMapped = Array.from([1, 2, 3], (value: Int, index: Int) => value * 10 + index)
  Console.info(syncMapped.join(","))

  const asyncMapped = await Array.from([1, 2, 3], async (value: Int, index: Int) => value * 10 + index)
  Console.info(asyncMapped.join(","))

  const produced = await Array.from(produce())
  const mappedProduced = await Array.from(produce(), async (value: Int, index: Int) => value + index)
  Console.info(produced.join(",") + "|" + mappedProduced.join(","))

  const indexed = Array.from(new Indexed())
  const indexedMapped = Array.from(new Indexed(), (value: Int, index: Int) => value + index)
  Console.info(indexed.join(",") + "|" + indexedMapped.join(","))

  const codePoints = Array.from("a💡")
  const mappedCodePoints = Array.from("a💡", (value: String, index: Int) => value + index.toString())
  Console.info(codePoints.join(",") + "|" + mappedCodePoints.join(","))
}

await main()
"#,
        "2:1\n10,21,32\n10,21,32\n4,5|4,6\n0,2,4|0,3,6\na,💡|a0,💡1\n",
    );
}

#[test]
fn runs_map_runtime_semantics() {
    assert_run(
        r#"
import { Map, Iterator } from "std/collections"

const pairs: Array<[String, Int]> = [["a", 1], ["b", 2]]
const map = new Map<String, Int>(pairs)
const chained = map.set("c", 3)
const chainedSame = chained === map
const deleted = map.delete("c")
const deletedMissing = map.delete("c")
const clone = map.clone()
clone.set("d", 4)
clone.delete("a")
const keysCursor = map.keys()
const cursorIsIterator = keysCursor instanceof Iterator
Console.info(
  map.size.toString() + ":" + (map.get("a") ?? -1).toString() + ":" +
  map.has("b").toString() + ":" + chainedSame.toString() + ":" +
  deleted.toString() + ":" + deletedMissing.toString() + ":" +
  clone.size.toString() + ":" + clone.has("a").toString() + ":" +
  (map.get("missing") === undefined).toString() + ":" +
  cursorIsIterator.toString()
)

const entries = map.entries().toArray()
const mappedKeys = map.keys().map((key: String) => key + "!").toArray()
const mappedValues = map.values().map((value: Int) => value + 1).toArray()
Console.info(
  entries[0][0] + entries[0][1].toString() + ":" +
  entries[1][0] + entries[1][1].toString() + ":" +
  mappedKeys.join(",") + ":" + mappedValues.join(",")
)

let visited = ""
map.forEach((value: Int, key: String, source: Map<String, Int>) => {
  visited += key + value.toString() + source.size.toString() + ","
})
Console.info(visited)

const inserted = new Map<String, Int>()
const existing = inserted.getOrInsert("x", 1)
const hit = inserted.getOrInsert("x", 2)
let computedCalls = 0
const computedHit = inserted.getOrInsertComputed("x", (key: String) => {
  computedCalls += 1
  return 9
})
const computedNew = inserted.getOrInsertComputed("y", (key: String) => {
  computedCalls += 1
  return 5
})
Console.info(
  existing.toString() + ":" + hit.toString() + ":" + computedHit.toString() + ":" +
  (inserted.get("y") ?? -1).toString() + ":" + computedNew.toString() + ":" +
  inserted.size.toString() + ":" + computedCalls.toString()
)

const grouped = Map.groupBy([1, 2, 3, 4], (value: Int, index: Int) => value % 2)
const odds = grouped.get(1)
const evens = grouped.get(0)
const byIndex = Map.groupBy([10, 20, 30], (value: Int, index: Int) => index % 2)
const evenIndex = byIndex.get(0)
const oddIndex = byIndex.get(1)
Console.info(
  (odds?.join(",") ?? "") + "|" + (evens?.join(",") ?? "") + "|" +
  (evenIndex?.join(",") ?? "") + "|" + (oddIndex?.join(",") ?? "") + "|" +
  grouped.size.toString()
)

const cleared = new Map<String, Int>()
cleared.set("k", 1).set("j", 2)
cleared.clear()
Console.info(cleared.size.toString() + ":" + cleared.has("k").toString())
"#,
        "2:1:true:true:true:false:2:false:true:true\na1:b2:a!,b!:2,3\na12,b22,\n1:1:1:5:5:2:1\n1,3|2,4|10,30|20|2\n0:false\n",
    );
}

#[test]
fn runs_set_runtime_semantics() {
    assert_run(
        r#"
import { Set, Iterator } from "std/collections"

const set = new Set<Int>([1, 2, 3])
const added = set.add(4)
const addReturnedThis = added === set
const duplicateReturnedThis = set.add(2) === set
const hadFour = set.has(4)
const clone = set.clone()
clone.add(5)
const removed = set.delete(4)
const removedAgain = set.delete(4)
set.add(4)
const other = new Set<Int>([3, 4, 5])
const union = set.union(other)
const intersection = set.intersection(other)
const difference = set.difference(other)
const symmetric = set.symmetricDifference(other)
Console.info(
  set.size.toString() + ":" + addReturnedThis.toString() + ":" +
  duplicateReturnedThis.toString() + ":" + hadFour.toString() + ":" +
  clone.size.toString() + ":" + removed.toString() + ":" +
  removedAgain.toString()
)
Console.info(
  union.values().toArray().join(",") + "|" +
  intersection.values().toArray().join(",") + "|" +
  difference.values().toArray().join(",") + "|" +
  symmetric.values().toArray().join(",")
)

const small = new Set<Int>([1, 2])
const big = new Set<Int>([1, 2, 3])
Console.info(
  small.isSubsetOf(big).toString() + ":" + big.isSubsetOf(small).toString() + ":" +
  big.isSupersetOf(small).toString() + ":" + small.isSupersetOf(big).toString() + ":" +
  small.isDisjointFrom(new Set<Int>([3, 4])).toString() + ":" +
  small.isDisjointFrom(new Set<Int>([2, 4])).toString()
)

let visited = ""
set.forEach((value: Int, key: Int, source: Set<Int>) => {
  visited += value.toString() + key.toString() + source.size.toString() + ","
})
const entries = set.entries().toArray()
const mappedKeys = set.keys().map((value: Int) => value * 2).toArray()
const mappedValues = set.values().filter((value: Int) => value % 2 == 0).toArray()
const cursorIsIterator = set.keys() instanceof Iterator
Console.info(visited)
Console.info(
  entries[0][0].toString() + ":" + entries[0][1].toString() + ":" +
  mappedKeys.join(",") + ":" + mappedValues.join(",") + ":" +
  cursorIsIterator.toString()
)

const cleared = new Set<Int>([1, 2])
cleared.clear()
Console.info(cleared.size.toString() + ":" + cleared.has(1).toString())

const nan: Float = Float.getNaN()
const floats = new Set<Float>([nan, 1.0])
Console.info(floats.has(nan).toString() + ":" + floats.size.toString())

const spread = [...big]
Console.info(spread.join(","))
"#,
        "4:true:true:true:5:true:false\n1,2,3,4,5|3,4|1,2|1,2,5\ntrue:false:true:false:true:false\n114,224,334,444,\n1:1:2,4,6,8:2,4:true\n0:false\ntrue:2\n1,2,3\n",
    );
}

#[test]
fn runs_iterator_from_concat_and_helpers() {
    assert_run(
        r#"
import { Iterator, IteratorResult } from "std/collections"

let lazyCalls = 0
const lazy = Iterator.from([1, 2, 3, 4]).map((value: Int, index: Int) => {
  lazyCalls += 1
  return value * 10 + index
})
const beforeConsumption = lazyCalls
const mapped = lazy.toArray()
const afterConsumption = lazyCalls
Console.info(beforeConsumption.toString() + ":" + afterConsumption.toString() + ":" + mapped.join(","))

const chained = Iterator.from([1, 2, 3, 4, 5])
  .filter((value: Int, index: Int) => index % 2 == 0)
  .flatMap((value: Int, index: Int) => [value, -value])
  .drop(1)
  .take(3)
  .toArray()
Console.info(chained.join(","))

function* numbers() {
  yield 5
  yield 6
}
const concatenated = Iterator.concat([1, 2], numbers()).toArray()
Console.info(concatenated.join(","))

let forEachSum = 0
Iterator.from([2, 4, 6]).forEach((value: Int, index: Int) => {
  forEachSum += value + index
})
const reduced = Iterator.from([2, 4, 6]).reduce((acc: Int, value: Int, index: Int) => acc + value + index)
const seeded = Iterator.from([2, 4, 6]).reduce((acc: String, value: Int, index: Int) => acc + value.toString() + index.toString(), "s")
const allPositive = Iterator.from([2, 4, 6]).every((value: Int, index: Int) => value > index)
const anySix = Iterator.from([2, 4, 6]).some((value: Int, index: Int) => value == 6)
const found = Iterator.from([2, 4, 6]).find((value: Int, index: Int) => index == 1)
const missing = Iterator.from([2, 4, 6]).find((value: Int) => value == 5)
Console.info(
  forEachSum.toString() + ":" + reduced.toString() + ":" + seeded + ":" +
  allPositive.toString() + ":" + anySix.toString() + ":" +
  (found ?? -1).toString() + ":" + (missing ?? -1).toString()
)

const cursor = Iterator.from([1, 2, 3])
const firstStep = match (cursor.next()) {
  IteratorResult.Yield(value) => value.toString(),
  IteratorResult.Done(value) => "done",
}
cursor.dispose()
const afterDispose = match (cursor.next()) {
  IteratorResult.Yield(value) => "yielded",
  IteratorResult.Done(value) => "done",
}
Console.info(firstStep + ":" + afterDispose)
"#,
        "0:4:10,21,32,43\n-1,3,-3\n1,2,5,6\n15:15:s204162:true:true:4:-1\n1:done\n",
    );
}

#[test]
fn runs_custom_iterator_object_defaults_and_disposal() {
    assert_run(
        r#"
import { Iterator, IteratorResult } from "std/collections"

class Counter implements Iterator.Object<Int> {
  current: Int = 0
  disposed: Int = 0
  next(): IteratorResult<Int, void> {
    this.current += 1
    if (this.current > 4) return IteratorResult.Done(undefined)
    return IteratorResult.Yield(this.current)
  }
  iterator(): Counter { return this }
  dispose(): void { this.disposed += 1 }
}

const counter = new Counter()
const custom = counter
  .map((value: Int, index: Int) => value * 10 + index)
  .filter((value: Int) => value > 10)
  .toArray()
Console.info(custom.join(",") + ":" + counter.disposed.toString())

const takeSource = new Counter()
const firstTwo = takeSource.take(2).toArray()
Console.info(firstTwo.join(",") + ":" + takeSource.disposed.toString())

const findSource = new Counter()
const foundValue = findSource.find((value: Int) => value == 2)
Console.info((foundValue ?? -1).toString() + ":" + findSource.disposed.toString())

const direct = new Counter()
const viaFrom = Iterator.from(direct)
const directResult = viaFrom.map((value: Int) => value + 1).take(2).toArray()
Console.info(directResult.join(",") + ":" + direct.disposed.toString())

let wrappedDisposed = 0
class PlainCursor implements Iterator<Int, void> {
  current: Int = 0
  next(): IteratorResult<Int, void> {
    this.current += 1
    if (this.current > 3) return IteratorResult.Done(undefined)
    return IteratorResult.Yield(this.current)
  }
  iterator(): PlainCursor { return this }
  dispose(): void { wrappedDisposed += 1 }
}

function runScope(): void {
  using cursor = Iterator.from(new PlainCursor())
  const result = cursor.take(1).toArray()
  Console.info(result.join(","))
}
runScope()
Console.info(wrappedDisposed.toString())

const plain = new PlainCursor()
const wrapped = Iterator.from(plain)
const wrappedResult = wrapped.drop(1).toArray()
Console.info(wrappedResult.join(",") + ":" + wrappedDisposed.toString())
"#,
        "21,32,43:0\n1,2:1\n2:1\n2,3:1\n1\n1\n2,3:1\n",
    );
}

#[test]
fn runtime_installs_symbol_dispose_on_iterator_objects() {
    let javascript = run_tsh(
        r#"
import { Iterator } from "std/collections"
const cursor = Iterator.from([1, 2])
cursor.dispose()
"#,
    );
    assert!(
        javascript.contains("Symbol.dispose"),
        "expected generated runtime to wire Symbol.dispose:\n{javascript}"
    );
}

#[test]
fn traps_on_empty_array_reduce_without_initial_value() {
    assert_trap_run(
        r#"
const values: Array<Int> = []
const total = values.reduce((acc: Int, value: Int) => acc + value)
"#,
    );
    assert_trap_run(
        r#"
const values: Array<Int> = []
const total = values.reduceRight((acc: Int, value: Int) => acc + value)
"#,
    );
}

#[test]
fn traps_on_array_index_out_of_range() {
    assert_trap_run(
        r#"
const values = [1, 2, 3]
const value = values[-1]
"#,
    );
    assert_trap_run(
        r#"
const values = [1, 2, 3]
const value = values[5]
"#,
    );
}

#[test]
fn traps_on_invalid_iterator_limits_and_empty_reduce() {
    assert_trap_run(
        r#"
import { Iterator } from "std/collections"
const result = Iterator.from([1, 2, 3]).take(-1).toArray()
"#,
    );
    assert_trap_run(
        r#"
import { Iterator } from "std/collections"
const result = Iterator.from([1, 2, 3]).drop(-1).toArray()
"#,
    );
    assert_trap_run(
        r#"
import { Iterator } from "std/collections"
const result = Iterator.from([]).reduce((acc: Int, value: Int) => acc + value)
"#,
    );
}

#[test]
fn traps_on_invalid_array_flat_depth_and_unordered_comparator() {
    assert_trap_run(
        r#"
const nested = [[1]]
const result = nested.flat(-1)
"#,
    );
    assert_trap_run(
        r#"
import { Ordering } from "std/operator"
const result = [3, 1, 2].toSorted((left: Int, right: Int) => Ordering.Unordered)
"#,
    );
}
