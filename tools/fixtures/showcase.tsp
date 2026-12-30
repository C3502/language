// A complete, hand-readable tour of TSP.
//
// The file is organized into numbered sections so every enabled feature can be
// inspected in an editor (hover, go to definition, signature help, references,
// and rename) and executed on both the JavaScript and native backends. Every
// section prints a banner, and both backends must produce identical stdout.

import { Addition } from "std/operator"
import { Console } from "std/process"
import { type Disposable } from "std/types"
import { Array, Generator, IteratorResult, Map, Set } from "std/collections"
import { Promise } from "std/async"
import { Error, Platform, PlatformTarget, ArchitectureTarget, Architecture } from "std"
import { Node, useMacroContext, FunctionDeclaration } from "std/ast"

// 1. Numbers and strings -----------------------------------------------------
// Int and Float never convert implicitly. Template interpolation and explicit
// .toString() are the two ways to turn a number into text.

/** Prints a small Int/Float demonstration with template and explicit formatting. */
function demoNumbersAndStrings(): void {
  Console.info("=== 1. Numbers and strings ===")

  const count: Int = 42
  const scale: Float = 2.5
  const total: Float = scale + 0.25

  // Int division truncates toward zero and % keeps the remainder.
  const quotient: Int = count / 5
  const remainder: Int = count % 5

  Console.info(`[1] int: count=${count} quotient=${quotient} remainder=${remainder}`)
  Console.info(`[1] float: scale=${scale} total=${total}`)
  Console.info("[1] toString: " + count.toString() + " / " + total.toString())
}

// 2. Static function overloads -----------------------------------------------
// Each overload has its own body. Complete JSDoc drives Hover and SignatureHelp
// in the language server; rename/definition work on every call below.

/**
 * Formats an integer for display.
 * @param value The signed integer to format.
 * @returns A label of the form `int:<value>`.
 */
function describe(value: Int): String {
  return `int:${value.toString()}`
}

/**
 * Formats a floating-point number for display.
 * @param value The floating-point value to format.
 * @returns A label of the form `float:<value>`.
 */
function describe(value: Float): String {
  return `float:${value.toString()}`
}

/**
 * Formats text for display.
 * @param value The text to label.
 * @returns A label of the form `str:<value>`.
 */
function describe(value: String): String {
  return `str:${value}`
}

function demoOverloads(): void {
  Console.info("=== 2. Static function overloads ===")
  Console.info("[2] " + describe(42) + " | " + describe(2.5) + " | " + describe("hello"))
}

// 3. Classes, interfaces, inheritance, and operator protocols -----------------
// Constructor parameter properties declare and initialize fields. Labeled has
// a `default` interface method, and Vec2 participates in the Addition protocol
// so that `left + right` dispatches to Vec2.add.

interface Labeled {
  label(): String

  describe(): String {
    return "labeled(" + this.label() + ")"
  }
}

class Vec2 implements Addition<Vec2, Vec2>, Labeled {
  constructor(public x: Int, public y: Int) {}

  add(other: Vec2): Vec2 {
    return Vec2(this.x + other.x, this.y + other.y)
  }

  label(): String {
    return `Vec2(${this.x.toString()},${this.y.toString()})`
  }
}

class TaggedVec2 extends Vec2 {
  constructor(x: Int, y: Int, public tag: String) {
    super(x, y)
  }

  label(): String {
    return this.tag + ":" + `Vec2(${this.x.toString()},${this.y.toString()})`
  }
}

function demoClassesAndOperators(): void {
  Console.info("=== 3. Classes, interfaces, and operators ===")

  const left = Vec2(1, 2)
  const right = new Vec2(3, 4)
  const sum = left + right
  Console.info("[3] addition=" + sum.label() + " default=" + sum.describe())

  const tagged = new TaggedVec2(10, 20, "origin")
  Console.info("[3] inheritance=" + tagged.label() + " coords=" + (tagged.x + tagged.y).toString())
  const isVec2 = tagged instanceof Vec2
  const isTaggedVec2 = tagged instanceof TaggedVec2
  Console.info("[3] instanceof=" + isVec2.toString() + "/" + isTaggedVec2.toString())
}

// 4. Tagged enums and exhaustive match ---------------------------------------
// Variants carry typed payloads. `match` must cover every tag; a guarded arm
// does not prove exhaustiveness, so the unguarded Circle arm is still required.
// The Int match below shows an OR pattern and the `_` wildcard.

enum Shape {
  Circle(radius: Float),
  Rectangle(width: Float, height: Float),
  Empty()
}

function rectangleArea(width: Float, height: Float): Float {
  return width * height
}

/**
 * Describes a shape by matching every tagged variant.
 * @param shape The shape value to inspect.
 * @returns A human-readable description of the matched variant.
 */
function describeShape(shape: Shape): String {
  return match (shape) {
    Shape.Circle(radius) if (radius > 10.0) => "big-circle:" + radius.toString(),
    Shape.Circle(radius) => "circle:" + radius.toString(),
    Shape.Rectangle(width, height) => "rect:" + rectangleArea(width, height).toString(),
    Shape.Empty => "empty"
  }
}

function bucket(score: Int): String {
  return match (score) {
    (0 || 1) => "low",
    (2 || 3) => "mid",
    _ => "high"
  }
}

function demoEnumsAndMatch(): void {
  Console.info("=== 4. Tagged enums and match ===")
  Console.info("[4] " + describeShape(Shape.Circle(12.5)))
  Console.info("[4] " + describeShape(Shape.Circle(3.5)))
  Console.info("[4] " + describeShape(Shape.Rectangle(2.0, 4.5)))
  Console.info("[4] " + describeShape(Shape.Empty()))
  Console.info("[4] bucket=" + bucket(0) + "," + bucket(3) + "," + bucket(9))
}

// 5. Generic functions and collections ---------------------------------------
// Generic functions infer their type arguments. Arrays, Maps, and Sets keep
// insertion order; `for...of` visits values/entries while `for...in` visits the
// string key names of an object or array index positions.

/**
 * Returns the value unchanged while preserving its static type.
 * @typeParam T The value type.
 * @param value The value to pass through.
 * @returns The same value and type.
 */
function identity<T>(value: T): T {
  return value
}

/**
 * Returns the first array element, or a fallback when the array is empty.
 * @typeParam T The element type.
 * @param items The array to inspect.
 * @param fallback The value returned for an empty array.
 * @returns The first element or the fallback.
 */
function firstOr<T>(items: Array<T>, fallback: T): T {
  for (const item of items) {
    return item
  }
  return fallback
}

function demoGenericsAndCollections(): void {
  Console.info("=== 5. Generics and collections ===")

  Console.info("[5] identity=" + identity("tsp") + "," + identity(7).toString())
  const words: Array<String> = ["alpha", "beta"]
  const none: Array<Int> = []
  Console.info("[5] firstOr=" + firstOr(words, "none") + "," + firstOr(none, -1).toString())

  const numbers: Array<Int> = [3, 1, 4, 1, 5]
  let sum = 0
  let indices = ""
  for (const number of numbers) {
    sum = sum + number
  }
  for (const index in numbers) {
    indices = indices + index
  }
  Console.info("[5] array sum=" + sum.toString() + " indices=" + indices)

  const counts: Map<String, Int> = new Map<String, Int>()
  counts.set("alpha", 1).set("beta", 2).set("alpha", 3)
  let mapDump = ""
  for (const entry of counts) {
    if (mapDump.length > 0) {
      mapDump = mapDump + " "
    }
    mapDump = mapDump + entry[0] + ":" + entry[1].toString()
  }
  Console.info("[5] map size=" + counts.size.toString() + " " + mapDump)

  const unique: Set<Int> = new Set<Int>()
  unique.add(3).add(1).add(3).add(5)
  let setDump = ""
  for (const member of unique) {
    if (setDump.length > 0) {
      setDump = setDump + " "
    }
    setDump = setDump + member.toString()
  }
  Console.info("[5] set size=" + unique.size.toString() + " " + setDump)
}

// 6. Higher-order functions, captured closures, and trailing closures ---------
// makeCounter returns a closure that captures the mutable `current` binding.
// applyTwice receives a callback; applyWithSeed uses trailing-closure syntax.

interface IntSupplier {
  (): Int
}

interface IntTransform {
  (value: Int): Int
}

/**
 * Creates a stateful counter closure.
 * @param start The initial counter value.
 * @param step The amount added on each call.
 * @returns A callable closure returning the next counter value.
 */
function makeCounter(start: Int, step: Int): IntSupplier {
  let current = start
  return (): Int => {
    current = current + step
    return current
  }
}

function applyTwice(value: Int, transform: IntTransform): Int {
  return transform(transform(value))
}

function applyWithSeed(seed: Int, supplier: IntSupplier): Int {
  return seed + supplier()
}

function demoClosures(): void {
  Console.info("=== 6. Higher-order functions and closures ===")

  const next = makeCounter(3, 4)
  Console.info("[6] counter=" + next().toString() + "," + next().toString())

  const double: IntTransform = (value: Int): Int => value * 2
  Console.info("[6] applyTwice=" + applyTwice(5, double).toString())

  let captured = 1
  const total = applyWithSeed(10) {
    captured = captured + 2
    captured
  }
  Console.info("[6] trailing=" + total.toString() + " captured=" + captured.toString())
}

// 7. Deterministic resource disposal -----------------------------------------
// `using` registers Disposable values and releases them in LIFO order when the
// scope exits, including on return or break. Resource.dispose is idempotent.

class Resource implements Disposable<void> {
  private released: Boolean = false

  constructor(public readonly label: String) {}

  dispose(): void {
    if (!this.released) {
      this.released = true
      Console.info("[7] dispose " + this.label)
    }
  }
}

function releaseOnReturn(): void {
  using first = Resource("early-first")
  using second = Resource("early-second")
  Console.info("[7] early return")
  return
}

function demoResources(): void {
  Console.info("=== 7. Deterministic resource disposal ===")
  {
    using first = Resource("scope-first")
    using second = Resource("scope-second")
    Console.info("[7] leaving block")
  }
  releaseOnReturn()
}

// 8. Generators, delegation, and early-break cleanup -------------------------
// Generators are lazy, `yield*` delegates and forwards the completion value,
// and `for...of` disposes a generator on `break`, running its `finally` block.

/**
 * Yields integers in [start, end) and returns `end`.
 * @param start The inclusive start value.
 * @param end The exclusive upper bound and final return value.
 * @returns A generator of ascending integers.
 */
function* range(start: Int, end: Int): Generator<Int, Int> {
  let current = start
  while (current < end) {
    yield current
    current = current + 1
  }
  return end
}

function* delegatedSequence(): Generator<Int> {
  yield 0
  const completion = yield* range(1, 4)
  yield completion
  yield* [10, 20]
}

function* guardedSequence(tag: String): Generator<Int> {
  try {
    yield 1
    yield 2
    yield 3
  } finally {
    Console.info("[8] finally " + tag)
  }
}

/**
 * Renders one generator step by exhaustively matching IteratorResult.
 * @param step The Yield or Done result returned by next().
 * @returns A readable description of the step.
 */
function describeStep(step: IteratorResult<Int, Int>): String {
  return match (step) {
    IteratorResult.Yield(value) => "yield:" + value.toString(),
    IteratorResult.Done(value) => "done:" + (value === undefined ? "undefined" : value.toString())
  }
}

function demoGenerators(): void {
  Console.info("=== 8. Generators and iteration ===")

  let sequence = ""
  for (const value of delegatedSequence()) {
    if (sequence.length > 0) {
      sequence = sequence + " "
    }
    sequence = sequence + value.toString()
  }
  Console.info("[8] delegated=" + sequence)

  const steps = range(2, 5)
  Console.info("[8] " + describeStep(steps.next()))
  Console.info("[8] " + describeStep(steps.next()))
  Console.info("[8] " + describeStep(steps.next()))
  Console.info("[8] " + describeStep(steps.next()))
  Console.info("[8] " + describeStep(steps.next()))

  for (const value of guardedSequence("break")) {
    Console.info("[8] take " + value.toString())
    if (value === 2) {
      break
    }
  }
}

// 9. Conditional compilation by platform -------------------------------------
// Only the declaration whose @Platform matches the compilation target is kept.

@Platform(PlatformTarget.MacOS)
function platformName(): String {
  return "macOS"
}

@Platform(PlatformTarget.Linux)
function platformName(): String {
  return "Linux"
}

@Platform(PlatformTarget.Windows)
function platformName(): String {
  return "Windows"
}

function demoPlatform(): void {
  Console.info("=== 9. Conditional compilation ===")
  Console.info("[9] platform=" + platformName())
}

// 10. Compile-time macro -----------------------------------------------------
// The macro receives the annotated function node, reads the active target via
// useMacroContext(), and returns a freshly quoted helper. The annotated seed is
// replaced by macroSeed447(), which main() calls directly below.

macro definePlatformValue(fn: FunctionDeclaration, seed: Int): Node {
  const prefix = "function "
  const context = useMacroContext()
  const platform = context.getArchitectureTarget()

  const line = fn.getBody()
    ?.statements
    ?.[0]
    ?.getSourcePosition()
    ?.getLine()
    ?.toString()

  return quote {
    ${prefix}${fn.getIdentifier()?.getName()}${line}(): Int {
      return ${seed} + ${platform}
    }
  }
}

@definePlatformValue(41)
function macroSeed(): Int {
  return 0
}

// 11. Async, Promise, and error handling -------------------------------------
// async functions return Promise; await unwraps fulfillment and routes rejection
// into the enclosing try/catch while finally always runs.

async function loadNumber(shouldFail: Boolean): Promise<Int, Error> {
  if (shouldFail) {
    return await Promise.reject(Error("simulated failure"))
  }
  const base: Int = await Promise.resolve(21)
  return base * 2
}

async function demoAsync(): Promise<void> {
  Console.info("=== 11. Async, Promise, and errors ===")

  try {
    const value = await loadNumber(false)
    Console.info("[11] resolved=" + value.toString())
    const failed = await loadNumber(true)
    Console.info("[11] unreachable=" + failed.toString())
  } catch (error) {
    Console.info("[11] caught=" + error.message)
  } finally {
    Console.info("[11] finally")
  }

  const double: Promise.Handler<Int, Int> = (value: Int): Int => value * 2
  const chained = await Promise.resolve(21).then(double)
  Console.info("[11] chained=" + chained.toString())

  const recover: Promise.Handler<Error, Int> = (error: Error): Int => {
    Console.info("[11] recovered from=" + error.message)
    return 7
  }
  const recovered = await Promise.reject(Error("recoverable")).catch(recover)
  Console.info("[11] recovered=" + recovered.toString())
}

// 12. Entry point ------------------------------------------------------------

async function main(): Promise<void> {
  demoNumbersAndStrings()
  demoOverloads()
  demoClassesAndOperators()
  demoEnumsAndMatch()
  demoGenericsAndCollections()
  demoClosures()
  demoResources()
  demoGenerators()
  demoPlatform()

  Console.info("=== 10. Compile-time macros ===")
  Console.info("[10] generated=" + macroSeed449().toString())

  await demoAsync()
  Console.info("=== done ===")
}

await main()
