/**
 * Collection standard library module (`std/collections`).
 *
 * This file is an ambient declaration surface. Every exported entity is a
 * signature only; runtime behavior is supplied by the compiler/runtime.
 */

import type { Optional } from "std/types"
import type { IndexReadable, IndexWritable } from "std/operator"
import type { Comparable, Ordering } from "std/operator"
import { Throws, Inject } from "std"
import type { Error } from "std"
import type { Awaitable, Awaited, Disposable, Cloneable } from "std/types"
import type { Promise } from "std/async"

/**
 * Mutable, invariant sequence. Aliases observe the same writes. Methods that
 * create a copy allocate a new container and share any referenced elements.
 *
 * Direct indexing requires a finite integer in range. To look up an element
 * without risking a Trap, use `at`. Range arguments on methods such as `slice`
 * follow ECMAScript's integer conversion, treating `NaN` as zero and
 * truncating finite fractions toward zero. The array length limit is
 * `2 ** 32 - 1`. Synchronous operations that would exceed it trap.
 *
 * Sorting without a comparator is available only when the element type
 * implements `Comparable<T>`. Mutating sort, fill, copy, and reverse operations
 * return `this` so calls can be chained.
 *
 * @typeParam T The type of elements stored in the sequence.
 * @example `const values: Array<Int> = Array.from([1, 2, 3])`
 */
export class Array<T> implements ReadonlyArray<T>, IndexReadable<Int, T>, IndexWritable<Int, T>, Iterable<T>, Cloneable {
  /**
   * Blocks direct construction. Arrays are created with array literals or
   * the `Array.from` factory.
   */
  private constructor()

  /**
   * Copies values from a synchronous iterable or indexed source. If a source
   * implements both protocols, its iterator takes precedence. Synchronous
   * arrays whose elements are themselves promises are copied synchronously
   * without awaiting the elements.
   * @typeParam T The input and output element type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items A source consumed in iteration or ascending index order.
   * @param mapper Omit or pass `undefined` to copy values directly.
   * @returns A new array, empty when the source yields or contains no elements.
   * @example `Array.from([1, 2])` produces `[1, 2]`.
   */
  static from<T, R = void>(items: Iterable<T, R> | Array.IndexedSource<T>, mapper?: undefined): Array<T>

  /**
   * Maps a synchronous iterable or indexed source with an asynchronous mapper.
   * The mapper result is awaited before the next element is collected. This
   * overload is selected only when the mapper returns a `Promise`.
   * @typeParam T The source element type.
   * @typeParam U The mapped element type after awaiting the mapper result.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items A source consumed in iteration or ascending index order.
   * @param mapper Receives each value and its zero-based output index and
   * returns a promise for the mapped value.
   * @returns A promise for a new array of mapped and awaited values. A rejected
   * mapper result rejects the promise with that reason.
   * @example `await Array.from([1, 2], async (value) => value * 2)` produces `[2, 4]`.
   */
  @Inject(mapper)
  static from<T, U, R = void>(
    items: Iterable<T, R> | Array.IndexedSource<T>,
    mapper: Array.IndexedCallback<T, Promise<U, Error>>
  ): Promise<Array<Awaited<U>>, Error>

  /**
   * Maps a synchronous iterable or indexed source during collection. If both
   * protocols are available, iteration takes precedence. Mapping and reading
   * interleave, so a callback can affect values read on later steps.
   * @typeParam T The source element type.
   * @typeParam U The mapped element type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items A source consumed in iteration or ascending index order.
   * @param mapper Receives each value and its zero-based output index.
   * @returns A new array of mapped values.
   * @example `Array.from([2, 3], (value, index) => value + index)` produces `[2, 4]`.
   */
  @Throws(mapper)
  @Inject(mapper)
  static from<T, U, R = void>(
    items: Iterable<T, R> | Array.IndexedSource<T>,
    mapper: Array.IndexedCallback<T, U>
  ): Array<U>

  /**
   * Collects and optionally maps an asynchronous or mixed iterable. Each step
   * and each element is awaited sequentially, as in `for await...of`. This
   * overload is selected when the input iterator itself can yield promised
   * results.
   * @typeParam T The source element type before awaiting.
   * @typeParam U The mapper's immediate or promised return type. Omit the
   * mapper overload when no mapper is supplied.
   * @typeParam R The iterable's completion type, which is ignored.
   * @typeParam Output The iterable's immediate, promised, or mixed step type.
   * @param items The asynchronous source to consume.
   * @param mapper Receives each awaited value and its zero-based output index.
   * @returns A promise for a new array in source order. A rejected step,
   * element, or mapper result rejects the promise with `Error`.
   */
  @Inject(mapper)
  static from<
    T,
    U,
    R = void,
    Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>
  >(
    items: Iterable<T, R, Output>,
    mapper: Array.IndexedCallback<Awaited<T>, U>
  ): Promise<Array<Awaited<U>>, Error>

  /**
   * Collects an asynchronous or mixed iterable without a mapper, awaiting
   * each step and element sequentially.
   * @typeParam T The source element type before awaiting.
   * @typeParam R The iterable's completion type, which is ignored.
   * @typeParam Output The iterable's immediate, promised, or mixed step type.
   * @param items The asynchronous source to consume.
   * @param mapper Omit or pass `undefined` to collect awaited values directly.
   * @returns A promise for a new array in source order. A rejected step or
   * element rejects the promise with `Error`.
   */
  static from<
    T,
    R = void,
    Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>
  >(
    items: Iterable<T, R, Output>,
    mapper?: undefined
  ): Promise<Array<Awaited<T>>, Error>

  /**
   * The current element count. Length changes through collection operations.
   */
  readonly length: Int

  /**
   * Reads an element using the direct indexing rules.
   * @param index A finite integer in the range `[0, length)`.
   * @returns The stored element.
   * @trap If the index is negative, non-integral, non-finite, or out of bounds.
   */
  get(index: Int): T

  /**
   * Replaces an element through the index write protocol.
   * @param index A finite integer in the range `[0, length)`.
   * @param value The new element.
   * @returns No value.
   * @trap If the index does not identify an existing element.
   */
  set(index: Int, value: T): void

  /**
   * Looks up an element without trapping on an invalid index.
   * @param index A finite integer. Negative indices count from the end.
   * @returns The element, or `undefined` for a fraction, infinity, `NaN`, or
   * an index outside the sequence.
   * @example `[10, 20].at(-1)` is `20` and `[10, 20].at(2)` is `undefined`.
   */
  at(index: Int): Optional<T>

  /**
   * Copies this array and then appends the arguments in order. Each array
   * argument contributes its elements one level deep. Other values contribute
   * a single element.
   * @typeParam U The argument type. Use an explicit union type (`A | B`) for unrelated argument types.
   * @param items The values or arrays to append.
   * @returns A new shallow array, including when no arguments are supplied.
   * @example `[1, 2].concat([3, 4])` produces `[1, 2, 3, 4]`.
   */
  concat<U = never>(...items: U[]): Array<T | Array.FlattenElement<U>>

  /**
   * Copies a range into this array starting at `target`. Overlap behaves as
   * though the copied values were read first. The copy stops at either bound.
   * @param target The destination index. A negative value counts from the end.
   * @param start The inclusive source index, defaulting to zero. A negative value counts from the end.
   * @param end The exclusive source index. Defaults to `length`. A negative value counts from the end.
   * @returns This array, with its original length.
   * @example `[1, 2, 3, 4].copyWithin(1, 0, 3)` becomes `[1, 1, 2, 3]`.
   */
  copyWithin(target: Int, start?: Int, end?: Int): this

  /**
   * Creates a live forward iterator over index and element pairs.
   * @returns A fresh cursor yielding `[index, value]` tuples in ascending index order.
   */
  entries(): Iterator.Object<[Int, T]>

  /**
   * Tests elements in ascending index order until the callback returns `false`.
   * The scan is bounded by the starting length. Replacements made before an
   * index is visited are visible, and removed indices are skipped.
   * @param callback Receives the element, index, and this array.
   * @returns `true` if every visited element passes, including on an empty array.
   */
  @Throws(callback)
  @Inject(callback)
  every(callback: Array.Predicate<T, Array<T>>): Boolean

  /**
   * Assigns the same value to a range of existing indices.
   * @param value The value to store. References are shared across the filled slots.
   * @param start The inclusive start, defaulting to zero. Negative values count from the end.
   * @param end The exclusive end, defaulting to `length`. Negative values count from the end.
   * @returns This array. Bounds are clamped and an empty range makes no writes.
   */
  fill(value: T, start?: Int, end?: Int): this

  /**
   * Selects elements whose callback returns `true`, in ascending index order.
   * The scan is bounded by the starting length. Removes before a visit skip
   * the corresponding index if it no longer exists.
   * @param callback Receives the element, index, and this array.
   * @returns A new shallow array of the selected elements, possibly empty.
   * @example `[3, 1, 4].filter((value) => value > 2)` produces `[3, 4]`.
   */
  @Throws(callback)
  @Inject(callback)
  filter(callback: Array.Predicate<T, Array<T>>): Array<T>

  /**
   * Scans forward and stops at the first element whose predicate returns `true`.
   * The callback receives the non-optional element type.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The matching element or `undefined`, including for an empty array.
   */
  @Throws(predicate)
  @Inject(predicate)
  findFirst(predicate: Array.Predicate<T, Array<T>>): Optional<T>

  /**
   * Scans forward and stops at the first index whose predicate returns `true`.
   * The callback receives the non-optional element type.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The zero-based matching index or `-1` when none matches.
   */
  @Throws(predicate)
  @Inject(predicate)
  findFirstIndex(predicate: Array.Predicate<T, Array<T>>): Int

  /**
   * Scans from the last index toward zero and returns the first matching element.
   * The callback receives the non-optional element type.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The last matching element or `undefined` when none matches.
   */
  @Throws(predicate)
  @Inject(predicate)
  findLast(predicate: Array.Predicate<T, Array<T>>): Optional<T>

  /**
   * Scans from the last index toward zero and returns the first matching index.
   * The callback receives the non-optional element type.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The last zero-based matching index or `-1` when none matches.
   */
  @Throws(predicate)
  @Inject(predicate)
  findLastIndex(predicate: Array.Predicate<T, Array<T>>): Int

  /**
   * Copies the array, recursively expanding every nested array.
   * This no-argument overload flattens all nesting levels.
   * @returns A new array of the fully flattened elements.
   * @example `[[1, [2]], 3].flat()` produces `[1, 2, 3]`.
   */
  flat(): Array<Array.FlattenAtAnyDepth<T>>

  /**
   * Copies the array, expanding nested arrays up to `depth` levels.
   * @param depth The required flattening depth, a non-negative integer. Zero
   * copies the array without flattening.
   * @returns A new array containing the flattened elements in encounter order.
   * @trap If `depth` is negative.
   */
  flat(depth: Int): Array<Array.FlattenAtAnyDepth<T>>

  /**
   * Maps each element and expands array results one level into the output.
   * Consecutive results are appended in input index order.
   * @typeParam U The callback result type before flattening.
   * @param mapper Receives the element, index, and this array.
   * @returns A new array. An empty array returned by the mapper contributes no elements.
   * @example `[1, 2].flatMap((value) => [value, value])` produces `[1, 1, 2, 2]`.
   */
  @Throws(mapper)
  @Inject(mapper)
  flatMap<U>(mapper: Array.Mapper<T, U, Array<T>>): Array<Array.FlattenElement<U>>

  /**
   * Calls a visitor for each element in ascending index order, up to the
   * original length. Values are read when visited and absent indices are skipped.
   * @param callback Receives the element, index, and this array. Calls are synchronous.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Array.ForEachCallback<T, Array<T>>): void

  /**
   * Tests membership using SameValueZero, so `NaN` matches itself and signed
   * zeros match each other. Reference elements compare by identity.
   * @param searchElement The value to compare without coercion or `Equatable` callbacks.
   * @param fromIndex The inclusive starting index, defaulting to zero.
   * Negative values count from the end and clamp at zero.
   * @returns Whether a match exists. A start at or beyond `length` returns `false`.
   */
  includes(searchElement: T, fromIndex?: Int): Boolean

  /**
   * Searches forward for a matching element.
   * @param searchElement The value to compare using TSP `==` semantics.
   * @param fromIndex The inclusive starting index, defaulting to zero. Negative
   * values count from the end.
   * @returns The first matching index or `-1` when none matches.
   */
  firstIndexOf(searchElement: T, fromIndex?: Int): Int

  /**
   * Joins the string representations of the elements, using empty text for
   * `undefined`.
   * @param separator The text inserted between elements. Defaults to `","`.
   * @returns The joined string, or the empty string for an empty array.
   * @example `[1, 2].join(" / ")` produces `"1 / 2"`.
   */
  join(separator?: String): String

  /**
   * Creates a live forward iterator over indices.
   * @returns A fresh cursor yielding numbers from zero until the current end.
   */
  keys(): Iterator.Object<Int>

  /**
   * Searches backward for a matching element.
   * @param searchElement The value to compare using TSP `==` semantics.
   * @param fromIndex The inclusive start. Omit it to start at the last
   * element. Negative values count from the end. Starts before the sequence
   * cannot match.
   * @returns The last matching index at or before the start, or `-1`.
   */
  lastIndexOf(searchElement: T, fromIndex?: Int): Int

  /**
   * Transforms elements in ascending index order up to the original length.
   * At each step the callback sees the value currently at the index.
   * @typeParam U The element type after mapping.
   * @param mapper Receives the element, index, and this array.
   * @returns A new array holding the mapped values.
   */
  @Throws(mapper)
  @Inject(mapper)
  map<U>(mapper: Array.Mapper<T, U, Array<T>>): Array<U>

  /**
   * Removes the final element, decreasing the length by one when nonempty.
   * @returns The removed element, or `undefined` when the array is empty.
   */
  pop(): Optional<T>

  /**
   * Appends elements to the end in argument order.
   * @param items The elements to append.
   * @returns The new length. With no arguments it returns the current length.
   */
  push(...items: T[]): Int

  /**
   * Folds the array from left to right using the first element as the seed.
   * A single-element array returns that element without calling the reducer.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @returns The final accumulator.
   * @trap If the array is empty: calling `reduce` without an initial value on
   * an empty container triggers a Trap.
   */
  @Throws(callback)
  @Inject(callback)
  reduce(callback: Array.Reducer<T, T, Array<T>>): T

  /**
   * Folds the array in ascending index order, starting with an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @param initialValue The accumulator for the first call.
   * @returns The final accumulator, or `initialValue` on an empty array.
   * @example `[1, 2, 3].reduce((sum, value) => sum + value, 0)` produces `6`.
   */
  @Throws(callback)
  @Inject(callback)
  reduce<A>(callback: Array.Reducer<T, A, Array<T>>, initialValue: A): A

  /**
   * Folds the array from right to left using the final element as the seed.
   * A single-element array returns that element without calling the reducer.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @returns The final accumulator.
   * @trap If the array is empty: calling `reduceRight` without an initial
   * value on an empty container triggers a Trap.
   */
  @Throws(callback)
  @Inject(callback)
  reduceRight(callback: Array.Reducer<T, T, Array<T>>): T

  /**
   * Folds the array in descending index order, starting with an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @param initialValue The accumulator for the first call.
   * @returns The final accumulator, or `initialValue` on an empty array.
   */
  @Throws(callback)
  @Inject(callback)
  reduceRight<A>(callback: Array.Reducer<T, A, Array<T>>, initialValue: A): A

  /**
   * Reverses element order in place.
   * @returns This array, with its original length.
   */
  reverse(): this

  /**
   * Removes the first element and shifts the remaining elements toward zero.
   * @returns The removed element, or `undefined` when the array is empty.
   */
  shift(): Optional<T>

  /**
   * Takes a shallow copy of a contiguous range.
   * @param start The inclusive start, defaulting to zero. Negative values count from the end.
   * @param end The exclusive end, defaulting to `length`. Negative values count from the end.
   * @returns A new array. Bounds are clamped and a reversed or empty range gives an empty array.
   * @example `[1, 2, 3].slice(-2, -1)` produces `[2]`.
   */
  slice(start?: Int, end?: Int): Array<T>

  /**
   * Tests elements in ascending index order until the callback returns `true`.
   * The scan is bounded by the starting length.
   * @param callback Receives the element, index, and this array.
   * @returns Whether any element passes. An empty array returns `false`.
   */
  @Throws(callback)
  @Inject(callback)
  some(callback: Array.Predicate<T, Array<T>>): Boolean

  /**
   * Stably sorts the elements in place. This no-comparator overload is
   * available only when the element type implements `Comparable<T>`.
   * @typeParam Element The comparable element constraint. Defaults to `T`.
   * @returns This array, with equal elements in their original relative order.
   * @example `[2, 1].sort()` becomes `[1, 2]`.
   */
  sort<Element extends Comparable<T> = T>(): this

  /**
   * Stably sorts the elements in place using an explicit comparator.
   * @param comparator Receives two elements and returns their `Ordering`.
   * A consistent comparator does not mutate the sequence.
   * @returns This array, with equal elements in their original relative order.
   * @example `[10, 2, 1].sort((left, right) => left.compareTo(right))` becomes `[1, 2, 10]`.
   */
  @Throws(comparator)
  @Inject(comparator)
  sort(comparator: Array.Comparator<T>): this

  /**
   * Removes everything from a start index to the end.
   * @param start The inclusive start, clamped to the array bounds. Negative
   * values count from the end. Omit the argument for a no-op, or pass
   * `undefined` explicitly to start at zero.
   * @returns A new array of removed elements, empty when nothing was removed.
   */
  splice(start?: Int): Array<T>

  /**
   * Removes a range and inserts replacement elements at its start in place.
   * @param start The inclusive start, clamped to the bounds. Negative values count from the end.
   * @param deleteCount The number to remove, clamped to the remaining length.
   * A negative count or explicit `undefined` removes zero.
   * @param items The elements to insert in order.
   * @returns A new array of removed elements in their original order.
   * @example For `values = [1, 2, 3]`, `values.splice(1, 1, 7, 8)` returns `[2]` and leaves `[1, 7, 8, 3]`.
   */
  splice(start: Optional<Int>, deleteCount: Optional<Int>, ...items: T[]): Array<T>

  /**
   * Copies the elements in reverse index order.
   * @returns A new shallow array of the same length.
   */
  toReversed(): Array<T>

  /**
   * Creates a copy and stably sorts it. This no-comparator overload is
   * available only when the element type implements `Comparable<T>`.
   * @typeParam Element The comparable element constraint. Defaults to `T`.
   * @returns A new shallow array in sorted order.
   */
  toSorted<Element extends Comparable<T> = T>(): Array<T>

  /**
   * Creates a copy and stably sorts it using an explicit comparator.
   * @param comparator Receives two elements and returns their `Ordering`.
   * @returns A new shallow array, with equal elements in their original relative order.
   * @example `[10, 2, 1].toSorted((left, right) => left.compareTo(right))` produces `[1, 2, 10]`.
   */
  @Throws(comparator)
  @Inject(comparator)
  toSorted(comparator: Array.Comparator<T>): Array<T>

  /**
   * Copies the prefix before a start index.
   * @param start The first index to omit. Negative values count from the end.
   * Omission copies the whole array. Explicit `undefined` means zero.
   * @returns A new shallow array containing the retained prefix.
   */
  toSpliced(start?: Int): Array<T>

  /**
   * Copies the array with a range replaced, leaving the original length and
   * contents untouched.
   * @typeParam U The type of the inserted elements.
   * @param start The inclusive start, clamped to the bounds. Negative values count from the end.
   * @param skipCount The number of elements to omit. Negative values or explicit
   * `undefined` omit zero. An oversized count stops at the end.
   * @param items The replacements in insertion order.
   * @returns A new array containing the prefix, replacements, and remaining suffix.
   * @example `[1, 2, 3].toSpliced(1, 1, 8)` produces `[1, 8, 3]`.
   */
  toSpliced<U = never>(start: Optional<Int>, skipCount: Optional<Int>, ...items: U[]): Array<T | U>

  /**
   * Formats the array using its comma-separated `join` result.
   * @returns The string representation, empty for an empty array.
   */
  toString(): String

  /**
   * Inserts elements at the front in their argument order.
   * @param items The elements to prepend. Existing elements move to higher indices.
   * @returns The new length. With no arguments it returns the current length.
   */
  unshift(...items: T[]): Int

  /**
   * Creates a live forward iterator over elements. The current length and
   * values are read as the cursor advances.
   * @returns A fresh cursor starting at index zero.
   */
  values(): Iterator.Object<T>

  /**
   * Copies the array and replaces one position in the copy.
   * @typeParam U The replacement type.
   * @param index The index after integer conversion. Negative values count from the end.
   * @param value The replacement value.
   * @returns A new array of the same length with the chosen element replaced.
   * @trap If the converted index is outside the array.
   * @example `[1, 2, 3].with(-1, 9)` produces `[1, 2, 9]`.
   */
  with<U>(index: Int, value: U): Array<T | U>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over elements in ascending index order.
   */
  iterator(): Iterator<T>

  /**
   * Creates a shallow copy of this array.
   * @returns A new array containing the same elements in the same order.
   */
  clone(): this
}

/**
 * Helper interfaces and type computations used by `Array` and `ReadonlyArray`.
 */
export namespace Array {
  /**
   * Indexed source for array factories. A class can implement this interface
   * to expose its elements without implementing iteration.
   * @typeParam T The type returned by an indexed read.
   */
  export interface IndexedSource<T> extends IndexReadable<Int, T> {
    /**
     * The element count as a nonnegative finite integer. The source must
     * provide readable values for each index from zero up to this count.
     */
    readonly length: Int
  }

  /**
   * Callback that receives a value and its zero-based position.
   * @typeParam T The input value type.
   * @typeParam R The callback result type.
   */
  export interface IndexedCallback<T, R> {
    /**
     * Processes one value at its position in the operation.
     * @param value The input value.
     * @param index The zero-based input position.
     * @returns The result consumed by the calling operation.
     */
    (value: T, index: Int): R
  }

  /**
   * Predicate used by search, test, and filter operations.
   * @typeParam T The element type.
   * @typeParam Source The receiver type visible to the callback.
   */
  export interface Predicate<T, Source = ReadonlyArray<T>> {
    /**
     * Tests an element at its index.
     * @param value The element at that index when visited.
     * @param index The zero-based input index.
     * @param array The source array or view.
     * @returns Whether the element matches the predicate.
     */
    (value: T, index: Int, array: Source): Boolean
  }

  /**
   * Mapping callback that also exposes the source array.
   * @typeParam T The element type.
   * @typeParam U The callback result type.
   * @typeParam Source The receiver type visible to the callback.
   */
  export interface Mapper<T, U, Source = ReadonlyArray<T>> {
    /**
     * Transforms an element at its index.
     * @param value The element at that index when visited.
     * @param index The zero-based input index.
     * @param array The source array or view.
     * @returns The transformed value.
     */
    (value: T, index: Int, array: Source): U
  }

  /**
   * Synchronous visitor callback for `forEach`.
   * @typeParam T The element type.
   * @typeParam Source The receiver type visible to the callback.
   */
  export interface ForEachCallback<T, Source = ReadonlyArray<T>> {
    /**
     * Visits an element at its index.
     * @param value The element at that index when visited.
     * @param index The zero-based input index.
     * @param array The source array or view.
     * @returns No value.
     */
    (value: T, index: Int, array: Source): void
  }

  /**
   * Fold callback for `reduce` and `reduceRight`.
   * @typeParam T The element type.
   * @typeParam A The accumulator type.
   * @typeParam Source The receiver type visible to the callback.
   */
  export interface Reducer<T, A, Source = ReadonlyArray<T>> {
    /**
     * Incorporates an element into the accumulator.
     * @param accumulator The explicit or inferred seed, or the prior callback result.
     * @param value The current element.
     * @param index The original zero-based index of the element.
     * @param array The source array or view.
     * @returns The next accumulator.
     */
    (accumulator: A, value: T, index: Int, array: Source): A
  }

  /**
   * Synchronous comparator for array sorting.
   * @typeParam T The type of values being compared.
   */
  export interface Comparator<T> {
    /**
     * Orders two elements. A consistent comparator gives the same result for
     * the same inputs and obeys transitivity.
     * @param left The first element.
     * @param right The second element.
     * @returns The ordering of `left` relative to `right`.
     */
    (left: T, right: T): Ordering
  }

  /**
   * Element type after expanding an array value by one level. A read-only
   * view can also refer to a sequence with a different runtime identity.
   * @typeParam T The value being copied or expanded.
   */
  export type FlattenElement<T> {
    return match (T) {
      Array<infer Element> => Element,
      ReadonlyArray<infer Element> => T | Element,
      _ => T
    }
  }

  /**
   * Union of element types available while flattening nested arrays.
   * @typeParam T The original element type.
   */
  export type FlattenAtAnyDepth<T> {
    return match (T) {
      Array<infer Element> => FlattenAtAnyDepth<Element>,
      ReadonlyArray<infer Element> => FlattenAtAnyDepth<Element>,
      _ => T
    }
  }
}

/**
 * Covariant, shallow read-only view of a sequence. Changes made through a
 * mutable alias remain visible. Copying methods return new mutable arrays.
 * @typeParam T The type of elements visible through the view.
 */
export interface ReadonlyArray<T> extends Array.IndexedSource<T>, Iterable<T> {
  /**
   * The current element count as a nonnegative finite integer.
   */
  readonly length: Int

  /**
   * Reads a stored element by direct index.
   * @param index A finite integer in `[0, length)`.
   * @returns The element at that index.
   * @trap If the index is negative, non-integral, non-finite, or out of bounds.
   */
  get(index: Int): T

  /**
   * Safely reads an element at an index.
   * @param index A finite integer. Negative indices count from the end.
   * @returns The element or `undefined` when the index is invalid or out of bounds.
   */
  at(index: Int): Optional<T>

  /**
   * Copies this sequence and appends each argument, expanding array arguments one level.
   * @typeParam U The argument type.
   * @param items The ordered values or arrays to append.
   * @returns A new shallow array.
   * @see Array.concat
   */
  concat<U = never>(...items: U[]): Array<T | Array.FlattenElement<U>>

  /**
   * Creates a live forward iterator over index and element pairs.
   * @returns A fresh cursor yielding `[index, value]` tuples in ascending index order.
   */
  entries(): Iterator.Object<[Int, T]>

  /**
   * Tests elements in ascending order and stops at the first failure.
   * @param callback Receives the element, index, and read-only source.
   * @returns `true` when all visited elements pass, including for an empty sequence.
   */
  @Throws(callback)
  @Inject(callback)
  every(callback: Array.Predicate<T, ReadonlyArray<T>>): Boolean

  /**
   * Copies only the elements that pass a test, in index order.
   * @param callback Receives the element, index, and read-only source.
   * @returns A new array of selected elements.
   */
  @Throws(callback)
  @Inject(callback)
  filter(callback: Array.Predicate<T, ReadonlyArray<T>>): Array<T>

  /**
   * Searches forward for the first element satisfying a test.
   * @param predicate Receives the element, index, and read-only source.
   * @returns The first matching element or `undefined`.
   */
  @Throws(predicate)
  @Inject(predicate)
  findFirst(predicate: Array.Predicate<T, ReadonlyArray<T>>): Optional<T>

  /**
   * Searches forward for the first index satisfying a test.
   * @param predicate Receives the element, index, and read-only source.
   * @returns The first matching index or `-1`.
   */
  @Throws(predicate)
  @Inject(predicate)
  findFirstIndex(predicate: Array.Predicate<T, ReadonlyArray<T>>): Int

  /**
   * Searches backward for an element satisfying a test.
   * @param predicate Receives the element, index, and read-only source.
   * @returns The last matching element or `undefined`.
   */
  @Throws(predicate)
  @Inject(predicate)
  findLast(predicate: Array.Predicate<T, ReadonlyArray<T>>): Optional<T>

  /**
   * Searches backward for an index satisfying a test.
   * @param predicate Receives the element, index, and read-only source.
   * @returns The last matching index or `-1`.
   */
  @Throws(predicate)
  @Inject(predicate)
  findLastIndex(predicate: Array.Predicate<T, ReadonlyArray<T>>): Int

  /**
   * Copies the sequence, recursively expanding every nested array.
   * This no-argument overload flattens all nesting levels.
   * @returns A new array of the fully flattened elements.
   */
  flat(): Array<Array.FlattenAtAnyDepth<T>>

  /**
   * Copies the sequence, expanding nested arrays up to the required depth.
   * @param depth The required flattening depth, a non-negative integer.
   * @returns A new array of the flattened elements.
   * @trap If `depth` is negative.
   */
  flat(depth: Int): Array<Array.FlattenAtAnyDepth<T>>

  /**
   * Maps elements in index order, expanding array results one level.
   * @typeParam U The mapper result type before flattening.
   * @param mapper Receives the element, index, and read-only source.
   * @returns A new array. Empty mapper arrays contribute zero elements.
   */
  @Throws(mapper)
  @Inject(mapper)
  flatMap<U>(mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<Array.FlattenElement<U>>

  /**
   * Visits elements synchronously in ascending index order up to the starting length.
   * @param callback Receives the element, index, and read-only source.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Array.ForEachCallback<T, ReadonlyArray<T>>): void

  /**
   * Tests membership using SameValueZero, including `NaN` matching itself.
   * @param searchElement The value to compare without coercion.
   * @param fromIndex The inclusive start, defaulting to zero. Negative values count from the end.
   * @returns Whether any element from the starting index matches.
   * @see Array.includes
   */
  includes(searchElement: T, fromIndex?: Int): Boolean

  /**
   * Searches forward for a matching element.
   * @param searchElement The value to compare using TSP `==` semantics.
   * @param fromIndex The inclusive start, defaulting to zero. Negative values count from the end.
   * @returns The first matching index or `-1`.
   */
  firstIndexOf(searchElement: T, fromIndex?: Int): Int

  /**
   * Joins the string representations of the elements, using empty text for
   * `undefined`.
   * @param separator The separator between elements, defaulting to `","`.
   * @returns The joined string, empty for an empty sequence.
   */
  join(separator?: String): String

  /**
   * Creates a live iterator over indices.
   * @returns A fresh cursor yielding indices in ascending order.
   */
  keys(): Iterator.Object<Int>

  /**
   * Searches backward for a matching element.
   * @param searchElement The value to compare using TSP `==` semantics.
   * @param fromIndex The inclusive start. Omission starts at the last index.
   * Negative values count from the end.
   * @returns The last matching index at or before the start, or `-1`.
   */
  lastIndexOf(searchElement: T, fromIndex?: Int): Int

  /**
   * Transforms elements in ascending index order up to the original length.
   * @typeParam U The transformed element type.
   * @param mapper Receives the element, index, and read-only source.
   * @returns A new array holding the mapped values.
   */
  @Throws(mapper)
  @Inject(mapper)
  map<U>(mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<U>

  /**
   * Folds forward from the first element.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @returns The final accumulator.
   * @trap If the sequence is empty: calling `reduce` without an initial value
   * on an empty container triggers a Trap.
   */
  @Throws(callback)
  @Inject(callback)
  reduce(callback: Array.Reducer<T, T, ReadonlyArray<T>>): T

  /**
   * Folds forward from an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @param initialValue The initial accumulator.
   * @returns The final accumulator, or `initialValue` for an empty sequence.
   */
  @Throws(callback)
  @Inject(callback)
  reduce<A>(callback: Array.Reducer<T, A, ReadonlyArray<T>>, initialValue: A): A

  /**
   * Folds backward from the final element.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @returns The final accumulator.
   * @trap If the sequence is empty: calling `reduceRight` without an initial
   * value on an empty container triggers a Trap.
   */
  @Throws(callback)
  @Inject(callback)
  reduceRight(callback: Array.Reducer<T, T, ReadonlyArray<T>>): T

  /**
   * Folds backward from an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @param initialValue The initial accumulator.
   * @returns The final accumulator, or `initialValue` for an empty sequence.
   */
  @Throws(callback)
  @Inject(callback)
  reduceRight<A>(callback: Array.Reducer<T, A, ReadonlyArray<T>>, initialValue: A): A

  /**
   * Creates a shallow copy of a contiguous range.
   * @param start The inclusive start, defaulting to zero. Negative values count from the end.
   * @param end The exclusive end, defaulting to `length`. Negative values count from the end.
   * @returns A new array of the elements in the clamped range.
   */
  slice(start?: Int, end?: Int): Array<T>

  /**
   * Tests elements in ascending order and stops at the first success.
   * @param callback Receives the element, index, and read-only source.
   * @returns Whether any visited element passes. An empty sequence returns `false`.
   */
  @Throws(callback)
  @Inject(callback)
  some(callback: Array.Predicate<T, ReadonlyArray<T>>): Boolean

  /**
   * Copies the elements in reverse index order.
   * @returns A new shallow array of the same length.
   */
  toReversed(): Array<T>

  /**
   * Creates a stably sorted copy. This no-comparator overload is available
   * only when the element type implements `Comparable<T>`.
   * @typeParam Element The comparable element constraint. Defaults to `T`.
   * @returns A new shallow array in sorted order.
   */
  toSorted<Element extends Comparable<T> = T>(): Array<T>

  /**
   * Creates a stably sorted copy using an explicit comparator.
   * @param comparator Receives two elements and returns their `Ordering`.
   * @returns A new shallow array in sorted order.
   */
  @Throws(comparator)
  @Inject(comparator)
  toSorted(comparator: Array.Comparator<T>): Array<T>

  /**
   * Copies the prefix before the given index.
   * @param start The first index to omit. Negative values count from the end.
   * Omission copies the entire sequence. Explicit `undefined` means zero.
   * @returns A new shallow array containing the retained prefix.
   */
  toSpliced(start?: Int): Array<T>

  /**
   * Copies the sequence, omitting a range and inserting new elements in its place.
   * @typeParam U The type of the inserted elements.
   * @param start The inclusive start. Negative values count from the end.
   * @param skipCount The number of elements to omit. Negative values and explicit
   * `undefined` omit zero.
   * @param items The replacements in insertion order.
   * @returns A new array containing the prefix, replacements, and remaining suffix.
   * @see Array.toSpliced
   */
  toSpliced<U = never>(start: Optional<Int>, skipCount: Optional<Int>, ...items: U[]): Array<T | U>

  /**
   * Formats the sequence using its comma-separated `join` result.
   * @returns The string representation, empty for an empty sequence.
   */
  toString(): String

  /**
   * Creates a live forward iterator over elements.
   * @returns A fresh cursor starting at index zero.
   */
  values(): Iterator.Object<T>

  /**
   * Copies the sequence with one element replaced.
   * @typeParam U The replacement type.
   * @param index The index after integer conversion. Negative values count from the end.
   * @param value The replacement.
   * @returns A new array of the same length.
   * @trap If the converted index is outside the sequence.
   */
  with<U>(index: Int, value: U): Array<T | U>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over elements in ascending index order.
   */
  iterator(): Iterator<T>
}

/**
 * Mutable, insertion-ordered map. Primitive keys compare with SameValueZero
 * (`NaN` equals itself and signed zeros share an entry with a stored key of
 * positive zero). Reference keys use identity unless they provide value
 * hashing and equality through `Hashable`. Equal keys must have equal hashes,
 * and equality and hash state must stay stable while a key is stored.
 *
 * Map aliases share updates. Iteration is live. Updating an existing entry
 * preserves its position, while deleting and reinserting it moves it to the end.
 * Map does not implement indexed read/write protocols; use `get`, `set`, and
 * `has`.
 *
 * @typeParam K The key type.
 * @typeParam V The stored value type.
 */
export class Map<K, V> implements ReadonlyMap<K, V>, ReadonlySetLike<K>, Iterable<[K, V]>, Cloneable {
  /**
   * Creates a new map and inserts entries in iteration order. A later entry
   * with an equal key replaces the value at that key's first position.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param iterable The synchronous source of key-value tuples. Omission or
   * `undefined` creates an empty map; `null` is not accepted. Tuples can be
   * read-only.
   * @example `new Map<string, Int>([["a", 1]])`
   */
  constructor<R = void>(iterable?: Iterable<readonly [K, V], R>)

  /**
   * Groups elements by the keys returned by a callback. Keys are ordered by
   * first encounter and each group preserves input order. A string input is
   * accepted because `String` implements `Iterable<String>`.
   * @typeParam T The input element type.
   * @typeParam Key A hashable group key type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items The synchronous iterable to consume.
   * @param callback Receives the element and its zero-based position and returns its group key.
   * @returns A new map with a new array per group, empty when the input is empty.
   * @example `Map.groupBy([1, 2, 3], (value) => value % 2)` puts `[1, 3]` under key `1`.
   */
  @Throws(callback)
  @Inject(callback)
  static groupBy<T, Key, R = void>(
    items: Iterable<T, R>,
    callback: Array.IndexedCallback<T, Key>
  ): Map<Key, Array<T>>

  /**
   * The current number of distinct keys, including keys mapped to `undefined`.
   * The value is always a nonnegative integer; negative states trap.
   */
  readonly size: Int

  /**
   * Removes every entry. Existing cursors skip removed entries and may visit
   * entries inserted after the clear if they are still active.
   * @returns No value.
   */
  clear(): void

  /**
   * Removes the entry for a key.
   * @param key The key to look up with the map's equality rules.
   * @returns `true` if the key was present and removed, otherwise `false`.
   */
  delete(key: K): Boolean

  /**
   * Creates a live iterator over key-value pairs in insertion order.
   * @returns A fresh cursor yielding `[key, value]` tuples. Editing a tuple
   * does not replace the corresponding map entry.
   */
  entries(): Iterator.Object<[K, V]>

  /**
   * Visits entries synchronously in insertion order. Entries deleted before
   * their turn are skipped. New entries, including a visited key that is
   * deleted and reinserted, can be visited later in the same traversal.
   * @param callback Receives the current value, key, and this map.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Map.Callback<K, V, Map<K, V>>): void

  /**
   * Looks up a key using the map's equality rules.
   * @param key The key to look up.
   * @returns The stored value or `undefined` if absent. Use `has` when
   * a stored value can also be `undefined`.
   */
  get(key: K): Optional<V>

  /**
   * Looks up a key and inserts a supplied value only if the key is absent.
   * A key mapped to `undefined` counts as present.
   * @param key The key to look up or insert.
   * @param value The value to insert on a miss. It is evaluated before the call.
   * @returns The existing value on a hit or the new value on a miss.
   * @example `counts.getOrInsert("apples", 0)` initializes a count only on the first lookup.
   */
  getOrInsert(key: K, value: V): V

  /**
   * Computes and stores a value on a miss. A present key bypasses the
   * callback, even when its value is `undefined`. If the callback inserts
   * the key itself, its result overwrites that entry at the position it
   * occupies after the callback.
   * @param key The key to look up or insert.
   * @param callback Computes the value from the key. A numeric negative zero
   * key is passed as positive zero.
   * @returns The existing value or the value produced by the callback.
   * @example `groups.getOrInsertComputed("even", (key) => Array.from([2])).push(4)` appends to the existing or new group.
   */
  @Throws(callback)
  @Inject(callback)
  getOrInsertComputed(key: K, callback: Map.Initializer<K, V>): V

  /**
   * Tests whether the map contains a key.
   * @param key The key to look up with the map's equality rules.
   * @returns `true` when an equal key is present, regardless of its stored value.
   */
  has(key: K): Boolean

  /**
   * Creates a live iterator over keys in insertion order.
   * @returns A fresh cursor yielding the stored key of each remaining entry.
   */
  keys(): Iterator.Object<K>

  /**
   * Inserts a new entry at the end or replaces the value of an existing entry
   * in place. Replacement retains the stored key and its position.
   * @param key The key to insert or update.
   * @param value The value to store.
   * @returns This map, allowing calls to be chained.
   */
  set(key: K, value: V): this

  /**
   * Creates a live iterator over values in key insertion order.
   * @returns A fresh cursor. Equal values under distinct keys are yielded separately.
   */
  values(): Iterator.Object<V>

  /**
   * Implements the TSP iteration protocol with the same traversal as `entries`.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  iterator(): Iterator<[K, V]>

  /**
   * Creates a shallow copy of this map.
   * @returns A new map containing the same entries in the same insertion order.
   */
  clone(): this
}

/**
 * Callback and helper interfaces used by `Map`.
 */
export namespace Map {
  /**
   * Callback for synchronous map traversal.
   * @typeParam K The key type.
   * @typeParam V The stored value type.
   * @typeParam Source The map receiver type visible to the callback.
   */
  export interface Callback<K, V, Source = ReadonlyMap<K, V>> {
    /**
     * Visits one entry, receiving the value before the key.
     * @param value The value stored at the time of the visit.
     * @param key The stored key.
     * @param map The traversed map or view.
     * @returns No value.
     */
    (value: V, key: K, map: Source): void
  }

  /**
   * Callback that creates a value for an absent map key.
   * @typeParam K The key type.
   * @typeParam V The value type.
   */
  export interface Initializer<K, V> {
    /**
     * Computes the new entry's value synchronously.
     * @param key The absent key, with numeric negative zero normalized to zero.
     * @returns The value to store.
     */
    (key: K): V
  }
}

/**
 * Nominal, shallow read-only view of a map. Updates through a mutable alias
 * remain visible, and referenced keys or values retain their identities.
 * Map does not expose indexed reading protocols; use `get` and `has`.
 * @typeParam K The key type.
 * @typeParam V The stored value type.
 */
export interface ReadonlyMap<K, V> extends ReadonlySetLike<K>, Iterable<[K, V]> {
  /**
   * Creates a live iterator over key-value tuples in insertion order.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  entries(): Iterator.Object<[K, V]>

  /**
   * Visits current entries synchronously in insertion order. Inserts and
   * removes through another alias can affect the remainder of the traversal.
   * @param callback Receives the value, key, and read-only map.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Map.Callback<K, V, ReadonlyMap<K, V>>): void

  /**
   * Looks up a key with the map's equality rules.
   * @param key The key to look up.
   * @returns The stored value or `undefined` for an absent key. Use `has` to
   * distinguish absence from a stored `undefined`.
   */
  get(key: K): Optional<V>

  /**
   * Creates a live iterator over keys in insertion order.
   * @returns A fresh cursor yielding the stored keys.
   */
  keys(): Iterator.Object<K>

  /**
   * Creates a live iterator over values in key insertion order.
   * @returns A fresh cursor that yields one value per entry.
   */
  values(): Iterator.Object<V>

  /**
   * Implements the TSP iteration protocol with the same traversal as `entries`.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  iterator(): Iterator<[K, V]>
}

/**
 * Nominal membership and key-iteration protocol for set operations. Maps
 * satisfy it through their keys. Custom implementations should use the same
 * equality for `has` and `keys` and keep `size` consistent with membership.
 * @typeParam T The member or key type.
 */
export interface ReadonlySetLike<T> {
  /**
   * The number of distinct members. The value is a nonnegative `Int`;
   * negative sizes trigger a Trap.
   */
  readonly size: Int

  /**
   * Checks membership without modifying the source.
   * @param value The value to look up.
   * @returns Whether an equal member is present.
   */
  has(value: T): Boolean

  /**
   * Creates a synchronous helper iterator over the keys in the source's order.
   * @returns A fresh cursor over members rather than map entries.
   */
  keys(): Iterator.Object<T>
}

/**
 * Mutable, insertion-ordered set of distinct values. Primitive values compare
 * with SameValueZero (`NaN` matches itself and signed zeros share a positive
 * zero entry). Reference values use identity unless they provide value hashing
 * and equality through `Hashable`. Equal values must have equal hashes. Keep
 * equality and hash state stable while an element is stored.
 *
 * Set aliases share updates. Set algebra creates shallow copies and can call
 * methods on its other operand. Use operands whose membership and keys are
 * consistent throughout the operation.
 *
 * @typeParam T The member type.
 */
export class Set<T> implements ReadonlySet<T>, ReadonlySetLike<T>, Iterable<T>, Cloneable {
  /**
   * Creates a set in source order. Later duplicate elements are skipped.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param iterable The synchronous source of elements. Omission or
   * `undefined` creates an empty set; `null` is not accepted.
   * @example `new Set<Int>([1, 2, 2])` produces a set with two members.
   */
  constructor<R = void>(iterable?: Iterable<T, R>)

  /**
   * The current number of distinct members. The value is a nonnegative `Int`;
   * negative sizes trigger a Trap.
   */
  readonly size: Int

  /**
   * Appends a value if no equal value is stored. A duplicate preserves the
   * existing value and its position.
   * @param value The value to add.
   * @returns This set, allowing calls to be chained.
   */
  add(value: T): this

  /**
   * Removes every member. Existing cursors skip removed members and may see
   * later additions if they are still active.
   * @returns No value.
   */
  clear(): void

  /**
   * Removes an equal member if present. Reinserting it later moves it to the end.
   * @param value The value to remove using the set's equality rules.
   * @returns `true` when a member was removed, otherwise `false`.
   */
  delete(value: T): Boolean

  /**
   * Copies the members of this set that are absent from the other operand.
   * The operation tests `other.has` when this set is smaller or the sizes
   * tie, and visits `other.keys` otherwise.
   * @param other The set-like collection of members to remove from the result.
   * @returns A new set with retained members in this set's insertion order.
   * @example `new Set([1, 2, 3]).difference(new Set([2]))` iterates as `1, 3`.
   */
  difference(other: ReadonlySetLike<T>): Set<T>

  /**
   * Creates a live iterator over entries in insertion order.
   * @returns A fresh cursor yielding a new `[value, value]` tuple per member,
   * with the same value in both positions.
   */
  entries(): Iterator.Object<[T, T]>

  /**
   * Visits members synchronously in insertion order. Deletion before a
   * member's turn skips it. Additions and delete-then-add operations can
   * extend the traversal.
   * @param callback Receives the value twice, followed by this set.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Set.Callback<T, Set<T>>): void

  /**
   * Checks membership using the set's equality rules.
   * @param value The value to look up.
   * @returns `true` if an equal member exists.
   */
  has(value: T): Boolean

  /**
   * Finds members common to both operands. When this set is smaller or the
   * sizes tie, matching elements come from this set in insertion order.
   * Otherwise they come from the other operand in its key order.
   * @param other The set-like operand providing its size, membership, and keys.
   * @returns A new set containing the common members.
   * @example `new Set([1, 2, 3]).intersection(new Set([3, 1]))` iterates as `3, 1`.
   */
  intersection(other: ReadonlySetLike<T>): Set<T>

  /**
   * Tests whether the operands have any member in common, stopping at the
   * first match. When this set is smaller or the sizes tie, the operation
   * tests `other.has`. Otherwise it visits `other.keys`.
   * @param other The set-like operand to compare.
   * @returns `true` when there is no common member, including if either operand is empty.
   */
  isDisjointFrom(other: ReadonlySetLike<T>): Boolean

  /**
   * Tests whether the other operand contains all of this set's members.
   * @param other The set-like operand providing membership tests.
   * @returns `true` for an empty receiver or when every member is in `other`.
   * A larger receiver cannot be a subset of a smaller operand.
   */
  isSubsetOf(other: ReadonlySetLike<T>): Boolean

  /**
   * Tests whether this set contains all the other operand's members.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand providing keys.
   * @returns `true` for an empty operand or when every key in `other` is
   * present. A smaller receiver cannot be a superset of a larger operand.
   */
  isSupersetOf<U>(other: ReadonlySetLike<U>): Boolean

  /**
   * Creates a live iterator over the members in insertion order.
   * @returns A fresh cursor over the same sequence as `values`.
   */
  keys(): Iterator.Object<T>

  /**
   * Collects members present in exactly one operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand to compare.
   * @returns A new set with this set's exclusive members first in insertion
   * order, followed by the other operand's exclusive members in key order.
   * @example `new Set([1, 2]).symmetricDifference(new Set([2, 3]))` iterates as `1, 3`.
   */
  symmetricDifference<U>(other: ReadonlySetLike<U>): Set<T | U>

  /**
   * Combines both operands, keeping the first representative of each member.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand whose keys are appended when absent.
   * @returns A new set with this set's members first in insertion order,
   * followed by previously absent keys from the other operand in key order.
   * @example `new Set([1, 2]).union(new Set([2, 3]))` iterates as `1, 2, 3`.
   */
  union<U>(other: ReadonlySetLike<U>): Set<T | U>

  /**
   * Creates a live iterator over the members in insertion order.
   * @returns A fresh cursor. Deleted unvisited members are skipped and
   * additions can be seen before exhaustion.
   */
  values(): Iterator.Object<T>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over the members in insertion order.
   */
  iterator(): Iterator<T>

  /**
   * Creates a shallow copy of this set.
   * @returns A new set containing the same members in the same insertion order.
   */
  clone(): this
}

/**
 * Callback interfaces used by `Set`.
 */
export namespace Set {
  /**
   * Callback for synchronous set traversal.
   * @typeParam T The member type.
   * @typeParam Source The set receiver type visible to the callback.
   */
  export interface Callback<T, Source = ReadonlySet<T>> {
    /**
     * Visits one member. The second argument mirrors the key position in a
     * map visitor.
     * @param value The member of the set.
     * @param key The same member again.
     * @param set The traversed set or view.
     * @returns No value.
     */
    (value: T, key: T, set: Source): void
  }
}

/**
 * Nominal, shallow read-only view of a set. Mutations through another alias
 * remain visible. Set algebra returns new mutable sets.
 * @typeParam T The member type.
 */
export interface ReadonlySet<T> extends ReadonlySetLike<T>, Iterable<T> {
  /**
   * Copies members absent from another operand.
   * @param other The set-like operand to subtract.
   * @returns A new set with retained members in this set's insertion order.
   */
  difference(other: ReadonlySetLike<T>): Set<T>

  /**
   * Creates a live iterator of member tuples in insertion order.
   * @returns A fresh cursor yielding `[value, value]` for each member.
   */
  entries(): Iterator.Object<[T, T]>

  /**
   * Visits members synchronously in insertion order. Changes through
   * another alias can affect the remaining traversal.
   * @param callback Receives the member twice, followed by the read-only set.
   * @returns No value.
   */
  @Throws(callback)
  @Inject(callback)
  forEach(callback: Set.Callback<T, ReadonlySet<T>>): void

  /**
   * Collects members common to both operands in the smaller operand's
   * order, using this set's order when sizes tie.
   * @param other The set-like operand to compare.
   * @returns A new set of common members.
   */
  intersection(other: ReadonlySetLike<T>): Set<T>

  /**
   * Tests whether the operands share a member.
   * @param other The set-like operand to compare.
   * @returns `true` when there is no shared member.
   */
  isDisjointFrom(other: ReadonlySetLike<T>): Boolean

  /**
   * Tests whether the other operand contains every member in this set.
   * @param other The set-like operand to check.
   * @returns `true` when all members are present, including for an empty receiver.
   */
  isSubsetOf(other: ReadonlySetLike<T>): Boolean

  /**
   * Tests whether this set contains every member in the other operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand whose keys are checked.
   * @returns `true` when all keys are present, including for an empty operand.
   */
  isSupersetOf<U>(other: ReadonlySetLike<U>): Boolean

  /**
   * Creates a live iterator over members in insertion order.
   * @returns A fresh cursor with the same traversal as `values`.
   */
  keys(): Iterator.Object<T>

  /**
   * Collects members present in exactly one operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand to compare.
   * @returns A new set with exclusive members of this set first, followed by
   * exclusive members from `other` in its key order.
   */
  symmetricDifference<U>(other: ReadonlySetLike<U>): Set<T | U>

  /**
   * Combines this set with another operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand whose keys are added.
   * @returns A new set in receiver insertion order followed by newly added
   * keys in the other operand's order.
   */
  union<U>(other: ReadonlySetLike<U>): Set<T | U>

  /**
   * Creates a live iterator over members in insertion order.
   * @returns A fresh cursor starting at the first member.
   */
  values(): Iterator.Object<T>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over the set members.
   */
  iterator(): Iterator<T>
}

/**
 * Single-pass cursor that yields elements and eventually reports completion.
 * Use `for await...of` with an iterable whose cursor can return a promise.
 * The interface merges with the `Iterator` namespace, which provides the
 * `Iterator.from`, `Iterator.concat`, `Iterator.Object` helper cursor, and
 * callback interfaces.
 * @typeParam T The yielded element type.
 * @typeParam R The completion value type. Defaults to `void`.
 * @typeParam Output The result of a step, either immediate, a `Promise`,
 * or an `Awaitable` of both. The default is a synchronous result.
 */
export interface Iterator<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  /**
   * Advances the cursor by one step.
   * @returns A `Yield` carrying the next element or a `Done` carrying the
   * completion value, in the declared output mode. Recoverable step failures
   * are reported by rejecting the promised result.
   */
  next(): Output
}

/**
 * Factories, callback interfaces, and the helper cursor type for `Iterator`.
 */
export namespace Iterator {
  /**
   * Callback that receives a value and a zero-based position.
   * @typeParam T The yielded element type.
   * @typeParam R The callback result type.
   */
  export interface IndexedCallback<T, R> {
    /**
     * Processes one yielded value.
     * @param value The current yielded element.
     * @param index The zero-based position within this traversal.
     * @returns The result consumed by the calling operation.
     */
    (value: T, index: Int): R
  }

  /**
   * Mapping callback for lazy iterator helpers.
   * @typeParam T The yielded element type.
   * @typeParam U The mapped element type.
   */
  export interface Mapper<T, U> {
    /**
     * Transforms a yielded value.
     * @param value The current yielded element.
     * @param index The zero-based position within this traversal.
     * @returns The mapped value.
     */
    (value: T, index: Int): U
  }

  /**
   * Predicate callback for iterator helpers.
   * @typeParam T The yielded element type.
   */
  export interface Predicate<T> {
    /**
     * Tests a yielded value.
     * @param value The current yielded element.
     * @param index The zero-based position within this traversal.
     * @returns Whether the value matches the predicate.
     */
    (value: T, index: Int): Boolean
  }

  /**
   * Visitor callback for `forEach`.
   * @typeParam T The yielded element type.
   */
  export interface Procedure<T> {
    /**
     * Visits a yielded value.
     * @param value The current yielded element.
     * @param index The zero-based position within this traversal.
     * @returns No value.
     */
    (value: T, index: Int): void
  }

  /**
   * Mapping callback that returns a synchronous source to flatten.
   * @typeParam T The outer yielded element type.
   * @typeParam U The inner yielded element type.
   * @typeParam Completion The inner completion type, which is ignored.
   */
  export interface FlatMapper<T, U, Completion = void> {
    /**
     * Produces the inner source for an outer value.
     * @param value The current outer element.
     * @param index The zero-based outer position.
     * @returns The iterable or iterator whose elements are yielded next.
     */
    (value: T, index: Int): Iterable<U, Completion> | Iterator<U, Completion>
  }

  /**
   * Fold callback for iterator reductions.
   * @typeParam T The yielded element type.
   * @typeParam A The accumulator type.
   */
  export interface Reducer<T, A> {
    /**
     * Incorporates the next value into the accumulator.
     * @param accumulator The seed or the prior callback result.
     * @param value The current yielded element.
     * @param index The zero-based index within this reduction's input.
     * @returns The next accumulator.
     */
    (accumulator: A, value: T, index: Int): A
  }

  /**
   * Synchronous iterable cursor with ECMAScript iterator helpers. Lazy
   * helpers share and advance the source cursor on demand. Terminal helpers
   * consume it immediately and release it on a short-circuit exit. Completion
   * payloads are ignored by helpers. Application-defined cursors can use
   * `Iterator.from` to acquire these methods.
   * @typeParam T The yielded element type.
   * @typeParam R The completion value type. Defaults to `void`.
   */
  export interface Object<T, R = void> extends Iterator<T, R>, Iterable<T, R>, Disposable<void> {
    /**
     * Lazily transforms the remaining elements, invoking the mapper when the
     * result cursor is advanced.
     * @typeParam U The mapped element type.
     * @param mapper Receives a value and its zero-based position in this traversal.
     * @returns A cursor yielding mapped values in source order.
     * @example `[1, 2].values().map((value) => value * 2).toArray()` produces `[2, 4]`.
     */
    default map<U>(mapper: Mapper<T, U>): Object<U>

    /**
     * Lazily yields the elements that pass a test, in source order.
     * @param predicate Receives each input and its zero-based input index, including rejected inputs.
     * @returns A cursor over the accepted elements.
     * @example `[1, 2, 3].values().filter((value) => value > 1).toArray()` produces `[2, 3]`.
     */
    default filter(predicate: Predicate<T>): Object<T>

    /**
     * Lazily maps each value to a synchronous source and yields its elements
     * before advancing the outer cursor. Early disposal releases an active
     * inner cursor before the outer cursor.
     * @typeParam U The inner element type.
     * @typeParam Completion The inner completion type, which is ignored.
     * @param mapper Receives an outer value and its zero-based position and
     * returns the iterable or iterator for that value.
     * @returns A cursor over the concatenated inner sequences.
     * @example `[1, 2].values().flatMap((value) => [value, -value]).toArray()` produces `[1, -1, 2, -2]`.
     */
    default flatMap<U, Completion = void>(mapper: FlatMapper<T, U, Completion>): Object<U>

    /**
     * Lazily yields at most the requested number of elements. Advancing the
     * result past its limit releases the source without reading another element.
     * @param limit The maximum count, a nonnegative `Int`. Zero produces an
     * empty cursor. A negative value triggers a Trap.
     * @returns A cursor over the prefix of the remaining elements.
     * @trap If `limit` is negative.
     * @example `[1, 2, 3].values().take(2).toArray()` produces `[1, 2]`.
     */
    default take(limit: Int): Object<T>

    /**
     * Lazily skips an initial prefix and then yields the remaining elements.
     * @param limit The number to skip, a nonnegative `Int`. A negative value
     * triggers a Trap.
     * @returns A cursor over the suffix, empty when the source is exhausted by skipping.
     * @trap If `limit` is negative.
     * @example `[1, 2, 3].values().drop(1).toArray()` produces `[2, 3]`.
     */
    default drop(limit: Int): Object<T>

    /**
     * Consumes the remaining elements and calls a visitor in order.
     * @param procedure Receives each value and its zero-based position in this traversal.
     * @returns No value.
     */
  @Throws(procedure)
  @Inject(procedure)
    default forEach(procedure: Procedure<T>): void

    /**
     * Consumes the remaining elements in order, using the first as the seed.
     * @param reducer Receives the accumulator, next element, and its index,
     * starting at index one for the second element.
     * @returns The final accumulator. With one remaining element, returns
     * that element without invoking the reducer.
     * @trap If there are no remaining elements: calling `reduce` without an
     * initial value on an empty cursor triggers a Trap.
     */
  @Throws(reducer)
  @Inject(reducer)
    default reduce(reducer: Reducer<T, T>): T

    /**
     * Consumes the remaining elements in order, using an explicit seed.
     * @typeParam A The accumulator type.
     * @param reducer Receives the accumulator, current element, and its zero-based index.
     * @param initialValue The accumulator for the first call.
     * @returns The final accumulator, or `initialValue` when the cursor is exhausted.
     */
  @Throws(reducer)
  @Inject(reducer)
    default reduce<A>(reducer: Reducer<T, A>, initialValue: A): A

    /**
     * Consumes all remaining elements in order.
     * @returns A new shallow array, empty if the cursor is exhausted.
     */
    default toArray(): Array<T>

    /**
     * Tests elements until one fails, disposing the cursor on that early exit.
     * @param predicate Receives a value and its zero-based position in this traversal.
     * @returns `true` if all remaining elements pass, including when none remain.
     * @example `[1, 2].values().every((value) => value > 0)` is `true`.
     */
  @Throws(predicate)
  @Inject(predicate)
    default every(predicate: Predicate<T>): Boolean

    /**
     * Tests elements until one passes, disposing the cursor on that early exit.
     * @param predicate Receives a value and its zero-based position in this traversal.
     * @returns `true` on the first passing element, otherwise `false`.
     */
  @Throws(predicate)
  @Inject(predicate)
    default some(predicate: Predicate<T>): Boolean

    /**
     * Consumes elements until the first match, then disposes the cursor.
     * @param predicate Receives a value and its zero-based position in this traversal.
     * @returns The first matching value or `undefined` on exhaustion.
     */
  @Throws(predicate)
  @Inject(predicate)
    default find(predicate: Predicate<T>): Optional<T>
  }

  /**
   * Lazily sequences synchronous iterables in argument order. The next
   * iterable is opened only after the preceding one is exhausted. Early
   * disposal releases the current input and leaves unopened inputs alone.
   * @typeParam T The yielded element type.
   * @typeParam R The source completion value type, which is ignored.
   * @param items The sources to open in order.
   * @returns A cursor over all source elements, immediately exhausted when there are no sources.
   * @example `Iterator.concat([1, 2], [3]).toArray()` produces `[1, 2, 3]`.
   */
  export function concat<T = never, R = void>(...items: Iterable<T, R>[]): Object<T>

  /**
   * Adapts a synchronous iterable or cursor to provide iterator helpers.
   * When the input provides both protocols, obtains its iteration cursor.
   * A wrapper releases its underlying cursor if it supports synchronous disposal.
   * @typeParam T The yielded element type.
   * @typeParam R The completion value type, preserved by direct stepping.
   * @param source The iterable or cursor to adapt.
   * @returns The obtained cursor if it already supports iterator helpers,
   * otherwise a wrapper sharing its current traversal position.
   * @example `Iterator.from<Int>(source).take(5).toArray()` collects at most five numbers.
   */
  export function from<T, R = void>(source: Iterable<T, R> | Iterator<T, R>): Object<T, R>
}

/**
 * Nominal protocol for values that provide a cursor through `iterator()`.
 * A sequence can return a fresh cursor, while a single-pass value such as
 * a generator returns itself. Loops consume `Yield` values and stop at
 * `Done`, discarding its payload.
 * @typeParam T The yielded element type.
 * @typeParam R The iterator's completion value type. Defaults to `void`.
 * @typeParam Output The result of a step, synchronous by default.
 */
export interface Iterable<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  /**
   * Obtains the cursor used by iteration. On early loop exit, TSP releases
   * the actual cursor when it implements `Disposable`.
   * @returns An iterator over this value.
   */
  iterator(): Iterator<T, R, Output>
}

/**
 * Suspended execution of a single-way generator. The body starts on its
 * first `next` call and yields until it returns or is released. Synchronous
 * generators run a step immediately. Asynchronous generators queue steps
 * in request order and report recoverable errors through promise rejection.
 * @typeParam T The yielded element type.
 * @typeParam R The final return value type. Defaults to `void`.
 * @typeParam Output The fixed step mode for this generator, synchronous
 * by default or promised for an asynchronous generator.
 */
export interface Generator<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> extends Iterator<T, R, Output>, Iterable<T, R, Output>, Disposable<void> {
  /**
   * Starts or resumes execution until the generator yields or finishes.
   * Completion and disposal permanently end execution.
   * @returns During active iteration, the next `Yield` or the final `Done` in
   * the generator's output mode.
   * @trap If a synchronous generator is resumed while it is already running.
   * @remarks v0.1.59 leaves the exact result of a call after completion or disposal open.
   */
  next(): Output

  /**
   * Exposes the generator's existing cursor for iteration.
   * @returns This generator at its current position.
   */
  iterator(): Generator<T, R, Output>

  /**
   * Requests termination and cleanup. Disposing a generator before its first
   * step prevents its body from running. Releasing a suspended generator runs
   * its cleanup. Completed and already disposed generators are unaffected.
   * An asynchronous generator queues the request behind pending steps.
   * @returns No value under the current `Disposable<void>` contract.
   * @trap If a running synchronous generator is disposed reentrantly.
   */
  dispose(): void
}

/**
 * Immutable tagged result of one iteration step. A payload retains its
 * ordinary value or reference semantics.
 * @typeParam T The yielded element type.
 * @typeParam R The value carried on completion. Defaults to `void`.
 */
export enum IteratorResult<T, R = void> {
  /**
   * Indicates that an element is available and iteration can continue.
   * @param value The element produced by this step.
   * @returns An immutable result carrying the `Yield` tag.
   */
  Yield(value: T),
  /**
   * Marks completion. A `for...of` or `for await...of` loop stops on this tag.
   * @param value The final result. A `void` completion has no usable payload.
   * @returns An immutable result carrying the `Done` tag.
   */
  Done(value: R)
}
