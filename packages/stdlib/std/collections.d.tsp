//! Collection standard library module (`std/collections`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only; runtime behavior is supplied by the compiler/runtime.

import type { Disposable, Hashable, IndexReadable, IndexWritable, Optional } from "std"
import type { Error, Intersection, Nullable, RangeError, Union } from "std"
import type { Awaitable } from "std/async"
import type { Awaited, AwaitedError, Promise } from "std/async"

/**
 * Mutable, invariant sequence. Aliases observe the same writes. Methods that
 * create a copy allocate a new container and share any referenced elements.
 *
 * Direct indexing requires an in-range finite integer. To look up an element
 * without risking a Trap, use `at`. Range arguments on methods such as `slice`
 * follow ECMAScript's integer conversion, treating `NaN` as zero and
 * truncating finite fractions toward zero. The array length limit is
 * `2 ** 32 - 1`. Synchronous operations that would exceed it trap.
 *
 * @typeParam T The type of elements stored in the sequence.
 */
export declare class Array<T> implements IndexReadable<Number, T>, IndexWritable<Number, T>, ReadonlyArray<T> {
  /** Creates a new empty sequence with length zero. */
  constructor()

  /**
   * Creates a new sequence containing two or more elements in argument order.
   * Use `Array.of` to create a single-element sequence.
   * @param first The element at index zero.
   * @param second The element at index one.
   * @param items Additional elements in the order supplied.
   */
  constructor(first: T, second: T, ...items: T[])

  /**
   * Copies values from a synchronous iterable or indexed source. If a source
   * implements both protocols, its iterator takes precedence.
   * @typeParam T The input and output element type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items A source consumed in iteration or ascending index order.
   * @param mapper Omit or pass `undefined` to copy values directly.
   * @returns A new array, empty when the source yields or contains no elements.
   */
  static from<T, R = void>(items: Union<Iterable<T, R>, IndexedArraySource<T>>, mapper?: undefined): Array<T>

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
  static from<T, U, R = void>(items: Union<Iterable<T, R>, IndexedArraySource<T>>, mapper: IndexedCallback<T, U>): Array<U>

  /**
   * Copies a string's Unicode code points in reading order.
   * @param items The string to iterate.
   * @param mapper Omit or pass `undefined` to copy code points directly.
   * @returns A new array with one string per code point.
   * @example `Array.from("a💡")` produces `["a", "💡"]`.
   */
  static from(items: String, mapper?: undefined): Array<String>

  /**
   * Transforms each Unicode code point in a string during collection.
   * @typeParam U The mapped element type.
   * @param items The string to iterate in reading order.
   * @param mapper Receives each code point string and its zero-based code point index.
   * @returns A new array of mapped values.
   */
  static from<U>(items: String, mapper: IndexedCallback<String, U>): Array<U>

  /**
   * Collects an indexed source or a synchronous, asynchronous, or mixed TSP
   * iterable. Iteration takes precedence and each step and element is awaited
   * sequentially, as in `for await...of`.
   * @typeParam T The source element type before awaiting.
   * @typeParam R The iterable's completion type, which is ignored.
   * @typeParam Output The iterable's immediate, promised, or mixed step type.
   * @param items The source to consume.
   * @param mapper Omit or pass `undefined` to collect awaited values directly.
   * @returns A promise for a new array in source order. A rejected step,
   * element, or required iterator release rejects the promise. Exceeding
   * the array length limit rejects with `RangeError`.
   */
  static fromAsync<
    T,
    R = void,
    Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>,
  >(items: Union<Iterable<T, R, Output>, IndexedArraySource<T>>, mapper?: undefined): Promise<Array<Awaited<T>>, Error>

  /**
   * Maps an indexed source or iterable while collecting it asynchronously.
   * This uses the same source precedence as the unmapped overload. Each
   * element and each mapper result is awaited before reading the next element.
   * @typeParam T The source element type before awaiting.
   * @typeParam U The mapper's immediate or promised return type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @typeParam Output The iterable's immediate, promised, or mixed step type.
   * @param items The source to consume.
   * @param mapper Receives each awaited value and its zero-based output index.
   * @returns A promise for a new array. A rejected step, element, mapper
   * result, or required iterator release stops or prevents fulfillment.
   * Exceeding the array length limit rejects with `RangeError`.
   * @example `await Array.fromAsync([2, 3], async (value) => value * 2)` produces `[4, 6]`.
   */
  static fromAsync<
    T,
    U,
    R = void,
    Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>,
  >(
    items: Union<Iterable<T, R, Output>, IndexedArraySource<T>>,
    mapper: IndexedCallback<Awaited<T>, U>,
  ): Promise<Array<Awaited<U>>, Error>

  /**
   * Collects a string's Unicode code points through the asynchronous factory.
   * @param items The string to iterate.
   * @param mapper Omit or pass `undefined` to collect code points directly.
   * @returns A promise for a new array of code point strings in reading order.
   * Exceeding the array length limit rejects with `RangeError`.
   */
  static fromAsync(items: String, mapper?: undefined): Promise<Array<String>, RangeError>

  /**
   * Maps the code points of a string in order, awaiting each mapper result.
   * @typeParam U The mapper's immediate or promised return type.
   * @param items The string to iterate.
   * @param mapper Receives each code point string and its zero-based code point index.
   * @returns A promise for a new array of mapped values. The first mapper
   * rejection stops collection and rejects the promise with that reason.
   * Exceeding the array length limit rejects with `RangeError`.
   */
  static fromAsync<U>(
    items: String,
    mapper: IndexedCallback<String, U>,
  ): Promise<Array<Awaited<U>>, Union<RangeError, Intersection<Error, AwaitedError<U>>>>

  /**
   * Tests whether a value has the canonical array runtime identity.
   * @param arg The value to inspect.
   * @returns `true` for an array, including through a read-only view of that
   * same array, and `false` for a separate array-like object or tuple.
   */
  static isArray(arg: unknown): Boolean

  /**
   * Creates a new array with one element per argument.
   * @typeParam T The element type.
   * @param items The elements in order, including a single numeric element.
   * @returns A new array whose length equals the argument count.
   * @example `Array.of(3)` produces `[3]`.
   */
  static of<T = never>(...items: T[]): Array<T>

  /** The current element count. Length changes through collection operations. */
  readonly length: Number

  /**
   * Reads an element using the direct indexing rules.
   * @param index A finite integer in the range `[0, length)`.
   * @returns The stored element.
   * @trap If the index is negative, non-integral, non-finite, or out of bounds.
   */
  get(index: Number): T

  /**
   * Replaces an element through the index write protocol.
   * @param index A finite integer in the range `[0, length)`.
   * @param value The new element.
   * @returns No value.
   * @trap If the index does not identify an existing element.
   */
  set(index: Number, value: T): void

  /**
   * Looks up an element without trapping on an invalid index.
   * @param index A finite integer. Negative indices count from the end.
   * @returns The element, or `undefined` for a fraction, infinity, `NaN`, or
   * an index outside the sequence.
   * @example `[10, 20].at(-1)` is `20` and `[10, 20].at(2)` is `undefined`.
   */
  at(index: Number): Optional<T>

  /**
   * Copies this array and then appends the arguments in order. Each array
   * argument contributes its elements one level deep. Other values contribute
   * a single element.
   * @typeParam U The argument type. Use an explicit `Union` for unrelated argument types.
   * @param items The values or arrays to append.
   * @returns A new shallow array, including when no arguments are supplied.
   * @example `[1, 2].concat([3, 4])` produces `[1, 2, 3, 4]`.
   */
  concat<U = never>(...items: U[]): Array<Union<T, FlattenArrayElement<U>>>

  /**
   * Copies a range into this array starting at `target`. Overlap behaves as
   * though the copied values were read first. The copy stops at either bound.
   * @param target The destination index. A negative value counts from the end.
   * @param start The inclusive source index, defaulting to zero. A negative value counts from the end.
   * @param end The exclusive source index. Defaults to `length`. A negative value counts from the end.
   * @returns This array, with its original length.
   * @example `Array.of(1, 2, 3, 4).copyWithin(1, 0, 3)` becomes `[1, 1, 2, 3]`.
   */
  copyWithin(target: Number, start?: Number, end?: Number): Array<T>

  /**
   * Creates a live forward iterator over index and element pairs.
   * @returns A fresh cursor yielding `[index, value]` tuples in ascending index order.
   */
  entries(): IteratorObject<[Number, T]>

  /**
   * Tests elements in ascending index order until the callback returns `false`.
   * The scan is bounded by the starting length. Replacements made before an
   * index is visited are visible, and removed indices are skipped.
   * @param callback Receives the element, index, and this array.
   * @returns `true` if every visited element passes, including on an empty array.
   */
  every(callback: ArrayCallback<T, Boolean, Array<T>>): Boolean

  /**
   * Assigns the same value to a range of existing indices.
   * @param value The value to store. References are shared across the filled slots.
   * @param start The inclusive start, defaulting to zero. Negative values count from the end.
   * @param end The exclusive end, defaulting to `length`. Negative values count from the end.
   * @returns This array. Bounds are clamped and an empty range makes no writes.
   */
  fill(value: T, start?: Number, end?: Number): Array<T>

  /**
   * Selects elements whose callback returns `true`, in ascending index order.
   * The scan is bounded by the starting length. Removes before a visit skip
   * the corresponding index if it no longer exists.
   * @param callback Receives the element, index, and this array.
   * @returns A new shallow array of the selected elements, possibly empty.
   * @example `[3, 1, 4].filter((value) => value > 2)` produces `[3, 4]`.
   */
  filter(callback: ArrayCallback<T, Boolean, Array<T>>): Array<T>

  /**
   * Scans forward and stops at the first matching value. If a callback
   * removes an unvisited element, its original index is tested with
   * `undefined` if it is still absent at the time of the visit.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The matching element or `undefined`, including for an empty array.
   */
  find(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Optional<T>

  /**
   * Scans forward and stops at the first matching index. A removed trailing
   * index within the starting length is visited with `undefined`.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The zero-based matching index or `-1` when none matches.
   */
  findIndex(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Number

  /**
   * Scans from the last initial index toward zero. A removed index is
   * visited with `undefined` if it is still absent at the time of the visit.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The last matching element or `undefined` when none matches.
   */
  findLast(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Optional<T>

  /**
   * Scans from the last initial index toward zero. A removed index is
   * visited with `undefined` if it is still absent at the time of the visit.
   * @param predicate Receives the element, index, and this array and returns whether it matches.
   * @returns The last zero-based matching index or `-1` when none matches.
   */
  findLastIndex(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Number

  /**
   * Copies the array, expanding nested arrays by one level in index order.
   * @returns A new array of the flattened elements.
   * @example `[[1, 2], [3]].flat()` produces `[1, 2, 3]`.
   */
  flat(): Array<FlattenArrayElement<T>>

  /**
   * Copies the array, expanding nested arrays up to the given depth.
   * @typeParam Depth The requested depth type. Literal zero and one retain
   * precision. Other depths include every level that may be returned.
   * @param depth `undefined` means one level. Zero and negative values copy
   * without flattening. Positive infinity expands every nested level.
   * @returns A new array containing elements in encounter order.
   */
  flat<Depth extends Optional<Number>>(depth: Depth): Array<FlattenArrayElementAtDepth<T, Depth>>

  /**
   * Maps each element and expands array results one level into the output.
   * Consecutive results are appended in input index order.
   * @typeParam U The callback result type before flattening.
   * @param mapper Receives the element, index, and this array.
   * @returns A new array. An empty array returned by the mapper contributes no elements.
   * @example `[1, 2].flatMap((value) => [value, value])` produces `[1, 1, 2, 2]`.
   */
  flatMap<U>(mapper: ArrayCallback<T, U, Array<T>>): Array<FlattenArrayElement<U>>

  /**
   * Calls a visitor for each element in ascending index order, up to the
   * original length. Values are read when visited and absent indices are skipped.
   * @param callback Receives the element, index, and this array. Calls are synchronous.
   * @returns No value.
   */
  forEach(callback: ArrayCallback<T, void, Array<T>>): void

  /**
   * Tests membership with SameValueZero, so `NaN` matches itself and signed
   * zeros match each other. Reference elements compare by identity.
   * @param searchElement The value to compare without coercion or `Equatable` callbacks.
   * @param fromIndex The inclusive starting index, defaulting to zero.
   * Negative values count from the end and clamp at zero.
   * @returns Whether a match exists. A start at or beyond `length` returns `false`.
   */
  includes(searchElement: unknown, fromIndex?: Number): Boolean

  /**
   * Searches forward using built-in strict equality, without coercion or
   * `Equatable` callbacks. `NaN` never matches.
   * @param searchElement The value to compare.
   * @param fromIndex The inclusive start, defaulting to zero. Negative values count from the end.
   * @returns The first matching index or `-1` when none matches.
   */
  indexOf(searchElement: unknown, fromIndex?: Number): Number

  /**
   * Converts elements to strings, with empty text for `null` or `undefined`.
   * @param separator The text inserted between elements. Defaults to `","`.
   * @returns The joined string, or the empty string for an empty array.
   * @example `[1, 2].join(" / ")` produces `"1 / 2"`.
   */
  join(separator?: String): String

  /**
   * Creates a live forward iterator over indices.
   * @returns A fresh cursor yielding numbers from zero until the current end.
   */
  keys(): IteratorObject<Number>

  /**
   * Searches backward using built-in strict equality, without coercion or
   * `Equatable` callbacks. `NaN` never matches.
   * @param searchElement The value to compare.
   * @param fromIndex The inclusive start. Omit it to start at the last
   * element. Explicit `undefined` starts at zero. Negative values count
   * from the end. Starts before the sequence cannot match.
   * @returns The last matching index at or before the start, or `-1`.
   */
  lastIndexOf(searchElement: unknown, fromIndex?: Number): Number

  /**
   * Transforms elements in ascending index order up to the original length.
   * At each step the callback sees the value currently at the index.
   * @typeParam U The element type after mapping.
   * @param callback Receives the element, index, and this array.
   * @returns A new array holding the callback results.
   */
  map<U>(callback: ArrayCallback<T, U, Array<T>>): Array<U>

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
  push(...items: T[]): Number

  /**
   * Folds toward the end of the array, using the first element as the seed.
   * A single-element array returns that element without calling the reducer.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @returns The final accumulator.
   * @trap If the array is empty.
   */
  reduce(callback: ArrayReducer<T, T, Array<T>>): T

  /**
   * Folds in ascending index order, starting with an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @param initialValue The accumulator for the first call.
   * @returns The final accumulator, or `initialValue` on an empty array.
   * @example `[1, 2, 3].reduce((sum, value) => sum + value, 0)` produces `6`.
   */
  reduce<A>(callback: ArrayReducer<T, A, Array<T>>, initialValue: A): A

  /**
   * Folds toward index zero, using the final element as the seed.
   * A single-element array returns that element without calling the reducer.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @returns The final accumulator.
   * @trap If the array is empty.
   */
  reduceRight(callback: ArrayReducer<T, T, Array<T>>): T

  /**
   * Folds in descending index order, starting with an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, current element, index, and this array.
   * @param initialValue The accumulator for the first call.
   * @returns The final accumulator, or `initialValue` on an empty array.
   */
  reduceRight<A>(callback: ArrayReducer<T, A, Array<T>>, initialValue: A): A

  /**
   * Reverses element order in place.
   * @returns This array, with its original length.
   */
  reverse(): Array<T>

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
  slice(start?: Number, end?: Number): Array<T>

  /**
   * Tests elements in ascending index order until the callback returns `true`.
   * The scan is bounded by the starting length.
   * @param callback Receives the element, index, and this array.
   * @returns Whether any element passes. An empty array returns `false`.
   */
  some(callback: ArrayCallback<T, Boolean, Array<T>>): Boolean

  /**
   * Stably sorts the elements in place. `undefined` sorts after other values.
   * @param comparator An optional ordering function. Omit it for lexicographic
   * ordering by the UTF-16 code units of string representations. Use a
   * comparator that is consistent and does not mutate the sequence.
   * @returns This array, with equal elements in their original relative order.
   * @example `Array.of(10, 2, 1).sort((left, right) => left - right)` becomes `[1, 2, 10]`.
   */
  sort(comparator?: ArrayComparator<T>): Array<T>

  /**
   * Removes everything from a start index to the end.
   * @param start The inclusive start, clamped to the array bounds. Negative
   * values count from the end. Omit the argument for a no-op, or pass
   * `undefined` explicitly to start at zero.
   * @returns A new array of removed elements, empty when nothing was removed.
   */
  splice(start?: Number): Array<T>

  /**
   * Removes a range and inserts replacement elements at its start in place.
   * @param start The inclusive start, clamped to the bounds. Negative values count from the end.
   * @param deleteCount The number to remove, clamped to the remaining length.
   * A negative count or explicit `undefined` removes zero.
   * @param items The elements to insert in order.
   * @returns A new array of removed elements in their original order.
   * @example For `values = [1, 2, 3]`, `values.splice(1, 1, 7, 8)` returns `[2]` and leaves `[1, 7, 8, 3]`.
   */
  splice(start: Optional<Number>, deleteCount: Optional<Number>, ...items: T[]): Array<T>

  /**
   * Formats elements using their locale-sensitive string conversions.
   * @returns The strings joined by the host locale's list separator. Nullish
   * elements contribute empty text and an empty array gives an empty string.
   */
  toLocaleString(): String

  /**
   * Copies the elements in reverse index order.
   * @returns A new shallow array of the same length.
   */
  toReversed(): Array<T>

  /**
   * Creates a stably sorted copy. `undefined` sorts after other values.
   * @param comparator An optional ordering function. Omit it for lexicographic
   * ordering by the UTF-16 code units of string representations.
   * @returns A new shallow array, with equal elements in their original relative order.
   */
  toSorted(comparator?: ArrayComparator<T>): Array<T>

  /**
   * Copies the prefix before a start index.
   * @param start The first index to omit. Negative values count from the end.
   * Omission copies the whole array. Explicit `undefined` means zero.
   * @returns A new shallow array containing the retained prefix.
   */
  toSpliced(start?: Number): Array<T>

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
  toSpliced<U = never>(start: Optional<Number>, skipCount: Optional<Number>, ...items: U[]): Array<Union<T, U>>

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
  unshift(...items: T[]): Number

  /**
   * Creates a live forward iterator over elements. The current length and
   * values are read as the cursor advances.
   * @returns A fresh cursor starting at index zero.
   */
  values(): IteratorObject<T>

  /**
   * Copies the array and replaces one position in the copy.
   * @typeParam U The replacement type.
   * @param index The index after integer conversion. Negative values count from the end.
   * @param value The replacement value.
   * @returns A new array of the same length with the chosen element replaced.
   * @trap If the converted index is outside the array.
   * @example `[1, 2, 3].with(-1, 9)` produces `[1, 2, 9]`.
   */
  with<U>(index: Number, value: U): Array<Union<T, U>>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over elements in ascending index order.
   */
  iterator(): Iterator<T>
}

/**
 * Nominal indexed source for array factories. A class can implement this
 * interface to expose its elements without implementing iteration.
 * @typeParam T The type returned by an indexed read.
 */
export interface IndexedArraySource<T> extends IndexReadable<Number, T> {
  /**
   * The element count as a nonnegative finite integer. The source must
   * provide readable values for each index from zero up to this count.
   */
  readonly length: Number
}

/**
 * Covariant, shallow read-only view of a sequence. Changes made through a
 * mutable alias remain visible. Copying methods return new mutable arrays.
 * @typeParam T The type of elements visible through the view.
 */
export interface ReadonlyArray<T> extends IndexedArraySource<T>, Iterable<T> {
  /**
   * Reads a stored element by direct index.
   * @param index A finite integer in `[0, length)`.
   * @returns The element at that index.
   * @trap If the index is negative, non-integral, non-finite, or out of bounds.
   */
  get(index: Number): T

  /**
   * Safely reads an element at an index.
   * @param index A finite integer. Negative indices count from the end.
   * @returns The element or `undefined` when the index is invalid or out of bounds.
   */
  at(index: Number): Optional<T>

  /**
   * Copies this sequence and appends each argument, expanding array arguments one level.
   * @typeParam U The argument type.
   * @param items The ordered values or arrays to append.
   * @returns A new shallow array.
   * @see Array.concat
   */
  concat<U = never>(...items: U[]): Array<Union<T, FlattenArrayElement<U>>>

  /**
   * Creates a live forward iterator over index and element pairs.
   * @returns A fresh cursor yielding `[index, value]` tuples in ascending index order.
   */
  entries(): IteratorObject<[Number, T]>

  /**
   * Tests elements in ascending order and stops at the first failure.
   * @param callback Receives the element, index, and read-only source.
   * @returns `true` when all visited elements pass, including for an empty sequence.
   */
  every(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Boolean

  /**
   * Copies only the elements that pass a test, in index order.
   * @param callback Receives the element, index, and read-only source.
   * @returns A new array of selected elements.
   */
  filter(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Array<T>

  /**
   * Searches forward for an element satisfying a test.
   * @param predicate Receives the element, index, and read-only source.
   * An index removed via another alias may be visited with `undefined`.
   * @returns The first matching element or `undefined`.
   */
  find(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Optional<T>

  /**
   * Searches forward for the index of an element satisfying a test.
   * @param predicate Receives the element or `undefined` at a removed index,
   * followed by the index and read-only source.
   * @returns The first matching index or `-1`.
   */
  findIndex(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Number

  /**
   * Searches backward for an element satisfying a test.
   * @param predicate Receives the element or `undefined` at a removed index,
   * followed by the index and read-only source.
   * @returns The last matching element or `undefined`.
   */
  findLast(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Optional<T>

  /**
   * Searches backward for the index of an element satisfying a test.
   * @param predicate Receives the element or `undefined` at a removed index,
   * followed by the index and read-only source.
   * @returns The last matching index or `-1`.
   */
  findLastIndex(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Number

  /**
   * Copies the sequence, expanding nested arrays one level in index order.
   * @returns A new array of the flattened elements.
   */
  flat(): Array<FlattenArrayElement<T>>

  /**
   * Copies the sequence, expanding nested arrays up to the requested depth.
   * @typeParam Depth The requested depth type.
   * @param depth `undefined` defaults to one, nonpositive values copy without
   * flattening, and positive infinity expands every nested level.
   * @returns A new array of the flattened elements.
   * @see Array.flat
   */
  flat<Depth extends Optional<Number>>(depth: Depth): Array<FlattenArrayElementAtDepth<T, Depth>>

  /**
   * Maps elements in index order, expanding array results one level.
   * @typeParam U The mapper result type before flattening.
   * @param mapper Receives the element, index, and read-only source.
   * @returns A new array. Empty mapper arrays contribute zero elements.
   */
  flatMap<U>(mapper: ArrayCallback<T, U, ReadonlyArray<T>>): Array<FlattenArrayElement<U>>

  /**
   * Visits elements synchronously in ascending index order up to the starting length.
   * @param callback Receives the element, index, and read-only source.
   * @returns No value.
   */
  forEach(callback: ArrayCallback<T, void, ReadonlyArray<T>>): void

  /**
   * Tests membership using SameValueZero, including `NaN` matching itself.
   * @param searchElement The value to compare without coercion.
   * @param fromIndex The inclusive start, defaulting to zero. Negative values count from the end.
   * @returns Whether any element from the starting index matches.
   * @see Array.includes
   */
  includes(searchElement: unknown, fromIndex?: Number): Boolean

  /**
   * Searches forward using built-in strict equality. `NaN` never matches.
   * @param searchElement The value to compare without coercion.
   * @param fromIndex The inclusive start, defaulting to zero. Negative values count from the end.
   * @returns The first matching index or `-1`.
   */
  indexOf(searchElement: unknown, fromIndex?: Number): Number

  /**
   * Joins the string representations of the elements, using empty text for
   * `null` and `undefined`.
   * @param separator The separator between elements, defaulting to `","`.
   * @returns The joined string, empty for an empty sequence.
   */
  join(separator?: String): String

  /**
   * Creates a live iterator over indices.
   * @returns A fresh cursor yielding indices in ascending order.
   */
  keys(): IteratorObject<Number>

  /**
   * Searches backward using built-in strict equality. `NaN` never matches.
   * @param searchElement The value to compare without coercion.
   * @param fromIndex The inclusive start. Omission starts at the last index.
   * Explicit `undefined` starts at zero. Negative values count from the end.
   * @returns The last matching index at or before the start, or `-1`.
   */
  lastIndexOf(searchElement: unknown, fromIndex?: Number): Number

  /**
   * Transforms elements in ascending index order up to the original length.
   * @typeParam U The transformed element type.
   * @param callback Receives the element, index, and read-only source.
   * @returns A new array holding the callback results.
   */
  map<U>(callback: ArrayCallback<T, U, ReadonlyArray<T>>): Array<U>

  /**
   * Folds forward from the first element.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @returns The final accumulator.
   * @trap If the sequence is empty.
   */
  reduce(callback: ArrayReducer<T, T, ReadonlyArray<T>>): T

  /**
   * Folds forward from an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @param initialValue The initial accumulator.
   * @returns The final accumulator, or `initialValue` for an empty sequence.
   */
  reduce<A>(callback: ArrayReducer<T, A, ReadonlyArray<T>>, initialValue: A): A

  /**
   * Folds backward from the final element.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @returns The final accumulator.
   * @trap If the sequence is empty.
   */
  reduceRight(callback: ArrayReducer<T, T, ReadonlyArray<T>>): T

  /**
   * Folds backward from an explicit seed.
   * @typeParam A The accumulator type.
   * @param callback Receives the accumulator, element, index, and read-only source.
   * @param initialValue The initial accumulator.
   * @returns The final accumulator, or `initialValue` for an empty sequence.
   */
  reduceRight<A>(callback: ArrayReducer<T, A, ReadonlyArray<T>>, initialValue: A): A

  /**
   * Creates a shallow copy of a contiguous range.
   * @param start The inclusive start, defaulting to zero. Negative values count from the end.
   * @param end The exclusive end, defaulting to `length`. Negative values count from the end.
   * @returns A new array of the elements in the clamped range.
   */
  slice(start?: Number, end?: Number): Array<T>

  /**
   * Tests elements in ascending order and stops at the first success.
   * @param callback Receives the element, index, and read-only source.
   * @returns Whether any visited element passes. An empty sequence returns `false`.
   */
  some(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Boolean

  /**
   * Formats elements using their locale-sensitive string conversions.
   * @returns The strings joined by the host locale's list separator.
   * @see Array.toLocaleString
   */
  toLocaleString(): String

  /**
   * Copies the elements in reverse index order.
   * @returns A new shallow array of the same length.
   */
  toReversed(): Array<T>

  /**
   * Creates a stably sorted copy, with `undefined` after other values.
   * @param comparator An optional ordering function. The default compares
   * the UTF-16 code units of string representations lexicographically.
   * @returns A new shallow array in sorted order.
   */
  toSorted(comparator?: ArrayComparator<T>): Array<T>

  /**
   * Copies the prefix before the given index.
   * @param start The first index to omit. Negative values count from the end.
   * Omission copies the entire sequence. Explicit `undefined` means zero.
   * @returns A new shallow array containing the retained prefix.
   */
  toSpliced(start?: Number): Array<T>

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
  toSpliced<U = never>(start: Optional<Number>, skipCount: Optional<Number>, ...items: U[]): Array<Union<T, U>>

  /**
   * Formats the sequence using its comma-separated `join` result.
   * @returns The string representation, empty for an empty sequence.
   */
  toString(): String

  /**
   * Creates a live forward iterator over elements.
   * @returns A fresh cursor starting at index zero.
   */
  values(): IteratorObject<T>

  /**
   * Copies the sequence with one element replaced.
   * @typeParam U The replacement type.
   * @param index The index after integer conversion. Negative values count from the end.
   * @param value The replacement.
   * @returns A new array of the same length.
   * @trap If the converted index is outside the sequence.
   */
  with<U>(index: Number, value: U): Array<Union<T, U>>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over elements in ascending index order.
   */
  iterator(): Iterator<T>
}

/**
 * Mutable, insertion-ordered map. Keys satisfy the `Hashable` constraint.
 * Primitive keys compare with SameValueZero (`NaN` equals itself and signed
 * zeros share an entry with a stored key of positive zero). Reference keys
 * use identity unless they provide value hashing and equality through
 * `Hashable`. Equal keys must have equal hashes, and equality and hash state
 * must stay stable while a key is stored.
 *
 * Map aliases share updates. Iteration is live. Updating an existing entry
 * preserves its position, while deleting and reinserting it moves it to the end.
 *
 * @typeParam K The key type.
 * @typeParam V The stored value type.
 */
export declare class Map<K extends Hashable, V> implements ReadonlyMap<K, V> {
  /**
   * Creates a new map and inserts entries in iteration order. A later entry
   * with an equal key replaces the value at that key's first position.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param iterable The synchronous source of key-value tuples. Omission,
   * `undefined`, or `null` creates an empty map. Tuples can be read-only.
   */
  constructor<R = void>(iterable?: Nullable<Iterable<readonly [K, V], R>>)

  /**
   * Groups elements by the keys returned by a callback. Keys are ordered by
   * first encounter and each group preserves input order.
   * @typeParam T The input element type.
   * @typeParam Key A hashable group key type.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param items The synchronous iterable to consume.
   * @param callback Receives the element and its zero-based position and returns its group key.
   * @returns A new map with a new array per group, empty when the input is empty.
   * @example `Map.groupBy([1, 2, 3], (value) => value % 2)` puts `[1, 3]` under key `1`.
   */
  static groupBy<T, Key extends Hashable, R = void>(items: Iterable<T, R>, callback: IndexedCallback<T, Key>): Map<Key, Array<T>>

  /**
   * Groups Unicode code point strings by a callback result.
   * @typeParam Key A hashable group key type.
   * @param items The string to traverse in code point order.
   * @param callback Receives the code point and its zero-based position.
   * @returns A new map with one array per group, preserving encounter order
   * for both the keys and the code points in each group.
   */
  static groupBy<Key extends Hashable>(items: String, callback: IndexedCallback<String, Key>): Map<Key, Array<String>>

  /** The current number of distinct keys, including keys mapped to `undefined`. */
  readonly size: Number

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
  entries(): IteratorObject<[K, V]>

  /**
   * Visits entries synchronously in insertion order. Entries deleted before
   * their turn are skipped. New entries, including a visited key that is
   * deleted and reinserted, can be visited later in the same traversal.
   * @param callback Receives the current value, key, and this map.
   * @returns No value.
   */
  forEach(callback: MapCallback<K, V, Map<K, V>>): void

  /**
   * Looks up a key using the map's equality rules. Bracket reads use this
   * same lookup.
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
   * @example `groups.getOrInsertComputed("even", () => Array.of(2)).push(4)` appends to the existing or new group.
   */
  getOrInsertComputed(key: K, callback: MapInitializer<K, V>): V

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
  keys(): IteratorObject<K>

  /**
   * Inserts a new entry at the end or replaces the value of an existing entry
   * in place. Replacement retains the stored key and its position.
   * @param key The key to insert or update.
   * @param value The value to store.
   * @returns This map, allowing calls to be chained.
   */
  set(key: K, value: V): Map<K, V>

  /**
   * Creates a live iterator over values in key insertion order.
   * @returns A fresh cursor. Equal values under distinct keys are yielded separately.
   */
  values(): IteratorObject<V>

  /**
   * Implements the TSP iteration protocol with the same traversal as `entries`.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  iterator(): IteratorObject<[K, V]>
}

/**
 * Nominal, shallow read-only view of a map. Updates through a mutable alias
 * remain visible, and referenced keys or values retain their identities.
 * @typeParam K The hashable key type.
 * @typeParam V The stored value type.
 */
export interface ReadonlyMap<K extends Hashable, V> extends IndexReadable<K, Optional<V>>, ReadonlySetLike<K>, Iterable<[K, V]> {
  /**
   * Creates a live iterator over key-value tuples in insertion order.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  entries(): IteratorObject<[K, V]>

  /**
   * Visits current entries synchronously in insertion order. Inserts and
   * removes through another alias can affect the remainder of the traversal.
   * @param callback Receives the value, key, and read-only map.
   * @returns No value.
   */
  forEach(callback: MapCallback<K, V, ReadonlyMap<K, V>>): void

  /**
   * Looks up a key with the map's equality rules, including through brackets.
   * @param key The key to look up.
   * @returns The stored value or `undefined` for an absent key. Use `has` to
   * distinguish absence from a stored `undefined`.
   */
  get(key: K): Optional<V>

  /**
   * Creates a live iterator over keys in insertion order.
   * @returns A fresh cursor yielding the stored keys.
   */
  keys(): IteratorObject<K>

  /**
   * Creates a live iterator over values in key insertion order.
   * @returns A fresh cursor that yields one value per entry.
   */
  values(): IteratorObject<V>

  /**
   * Implements the TSP iteration protocol with the same traversal as `entries`.
   * @returns A fresh cursor yielding `[key, value]` tuples.
   */
  iterator(): IteratorObject<[K, V]>
}

/**
 * Nominal membership and key-iteration protocol for set operations. Maps
 * satisfy it through their keys. Custom implementations should use the same
 * equality for `has` and `keys` and keep `size` consistent with membership.
 * @typeParam T The hashable member or key type.
 */
export interface ReadonlySetLike<T extends Hashable> {
  /** The number of distinct members, or positive infinity for an unbounded source. */
  readonly size: Number

  /**
   * Checks membership without modifying the source.
   * @param value The value to look up.
   * @returns Whether an equal member is present.
   */
  has(value: T): Boolean

  /**
   * Creates a synchronous iterator over the keys in the source's order.
   * @returns A fresh cursor over members rather than map entries.
   */
  keys(): Iterator<T>
}

/**
 * Mutable, insertion-ordered set of distinct hashable values. Primitive
 * values compare with SameValueZero (`NaN` matches itself and signed zeros
 * share a positive zero entry). Reference values use identity unless they
 * provide value hashing and equality through `Hashable`. Equal values must
 * have equal hashes. Keep equality and hash state stable while an element
 * is stored.
 *
 * Set aliases share updates. Set algebra creates shallow copies and can
 * call methods on its other operand. Use operands whose membership
 * and keys are consistent throughout the operation.
 *
 * @typeParam T The hashable member type.
 */
export declare class Set<T extends Hashable> implements ReadonlySet<T> {
  /**
   * Creates a set in source order. Later duplicate elements are skipped.
   * @typeParam R The iterable's completion type, which is ignored.
   * @param iterable The synchronous source of elements. Omission, `undefined`,
   * or `null` creates an empty set.
   */
  constructor<R = void>(iterable?: Nullable<Iterable<T, R>>)

  /** The current number of distinct members. */
  readonly size: Number

  /**
   * Appends a value if no equal value is stored. A duplicate preserves the
   * existing value and its position.
   * @param value The value to add.
   * @returns This set, allowing calls to be chained.
   */
  add(value: T): Set<T>

  /**
   * Removes every member. Existing cursors skip removed members and may
   * see later additions if they are still active.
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
   * @example `Set([1, 2, 3]).difference(Set([2]))` iterates as `1, 3`.
   */
  difference(other: ReadonlySetLike<T>): Set<T>

  /**
   * Creates a live iterator over entries in insertion order.
   * @returns A fresh cursor yielding a new `[value, value]` tuple per member,
   * with the same value in both positions.
   */
  entries(): IteratorObject<[T, T]>

  /**
   * Visits members synchronously in insertion order. Deletion before a
   * member's turn skips it. Additions and delete-then-add operations can
   * extend the traversal.
   * @param callback Receives the value twice, followed by this set.
   * @returns No value.
   */
  forEach(callback: SetCallback<T, Set<T>>): void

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
   * @example `Set([1, 2, 3]).intersection(Set([3, 1]))` iterates as `3, 1`.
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
  isSupersetOf<U extends Hashable>(other: ReadonlySetLike<U>): Boolean

  /**
   * Creates a live iterator over the members in insertion order.
   * @returns A fresh cursor over the same sequence as `values`.
   */
  keys(): IteratorObject<T>

  /**
   * Collects members present in exactly one operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand to compare.
   * @returns A new set with this set's exclusive members first in insertion
   * order, followed by the other operand's exclusive members in key order.
   * @example `Set([1, 2]).symmetricDifference(Set([2, 3]))` iterates as `1, 3`.
   */
  symmetricDifference<U extends Hashable>(other: ReadonlySetLike<U>): Set<Union<T, U>>

  /**
   * Combines both operands, keeping the first representative of each member.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand whose keys are appended when absent.
   * @returns A new set with this set's members first in insertion order,
   * followed by previously absent keys from the other operand in key order.
   * @example `Set([1, 2]).union(Set([2, 3]))` iterates as `1, 2, 3`.
   */
  union<U extends Hashable>(other: ReadonlySetLike<U>): Set<Union<T, U>>

  /**
   * Creates a live iterator over the members in insertion order.
   * @returns A fresh cursor. Deleted unvisited members are skipped and
   * additions can be seen before exhaustion.
   */
  values(): IteratorObject<T>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over the members in insertion order.
   */
  iterator(): IteratorObject<T>
}

/**
 * Nominal, shallow read-only view of a set. Mutations through another alias
 * remain visible. Set algebra returns new mutable sets.
 * @typeParam T The hashable member type.
 */
export interface ReadonlySet<T extends Hashable> extends ReadonlySetLike<T>, Iterable<T> {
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
  entries(): IteratorObject<[T, T]>

  /**
   * Visits members synchronously in insertion order. Changes through
   * another alias can affect the remaining traversal.
   * @param callback Receives the member twice, followed by the read-only set.
   * @returns No value.
   */
  forEach(callback: SetCallback<T, ReadonlySet<T>>): void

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
  isSupersetOf<U extends Hashable>(other: ReadonlySetLike<U>): Boolean

  /**
   * Creates a live iterator over members in insertion order.
   * @returns A fresh cursor with the same traversal as `values`.
   */
  keys(): IteratorObject<T>

  /**
   * Collects members present in exactly one operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand to compare.
   * @returns A new set with exclusive members of this set first, followed by
   * exclusive members from `other` in its key order.
   */
  symmetricDifference<U extends Hashable>(other: ReadonlySetLike<U>): Set<Union<T, U>>

  /**
   * Combines this set with another operand.
   * @typeParam U The hashable member type of the other operand.
   * @param other The set-like operand whose keys are added.
   * @returns A new set in receiver insertion order followed by newly added
   * keys in the other operand's order.
   */
  union<U extends Hashable>(other: ReadonlySetLike<U>): Set<Union<T, U>>

  /**
   * Creates a live iterator over members in insertion order.
   * @returns A fresh cursor starting at the first member.
   */
  values(): IteratorObject<T>

  /**
   * Implements the TSP iteration protocol with the same traversal as `values`.
   * @returns A fresh cursor over the set members.
   */
  iterator(): IteratorObject<T>
}

/**
 * Single-pass cursor that yields elements and eventually reports completion.
 * Use `for await...of` with an iterable whose cursor can return a promise.
 * @typeParam T The yielded element type.
 * @typeParam R The completion value type. Defaults to `void`.
 * @typeParam Output The result of a step, either immediate, a `Promise`,
 * or an `Awaitable` of both. The default is a synchronous result.
 */
interface Iterator<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  /**
   * Advances the cursor by one step.
   * @returns A `Yield` carrying the next element or a `Done` carrying the
   * completion value, in the declared output mode. Recoverable step failures
   * are reported by rejecting the promised result.
   */
  next(): Output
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
 * Synchronous iterable cursor with ECMAScript iterator helpers. Lazy helpers
 * share and advance the source cursor on demand. Terminal helpers consume it
 * immediately and release it on a short-circuit exit. Completion payloads
 * are ignored by helpers. Application-defined cursors can use `Iterator.from`
 * to acquire these methods.
 * @typeParam T The yielded element type.
 * @typeParam R The completion value type. Defaults to `void`.
 */
export type IteratorObject<T, R = void> = Intersection<Iterator<T, R>, IteratorHelpers<T, R>>

/**
 * Operations supplied by a synchronous helper cursor. Its callbacks run
 * synchronously and any cleanup performed by the helper must be synchronous.
 * @typeParam T The yielded element type.
 * @typeParam R The completion value type.
 */
interface IteratorHelpers<T, R> extends Iterable<T, R>, Disposable<void> {
  /**
   * Exposes this cursor to the TSP iteration protocol.
   * @returns This cursor at its current position.
   */
  iterator(): IteratorObject<T, R>

  /**
   * Ends the cursor and releases any active disposable input cursors.
   * A second call has no effect.
   * @returns No value.
   */
  dispose(): void

  /**
   * Lazily skips an initial prefix and then yields the remaining elements.
   * @param limit The number to skip, truncated toward zero. Positive
   * infinity skips every element of a finite source.
   * @returns A cursor over the suffix, empty when the source is exhausted by skipping.
   * @trap If `limit` is `NaN` or its integer conversion is negative.
   * @example `[1, 2, 3].values().drop(1).toArray()` produces `[2, 3]`.
   */
  drop(limit: Number): IteratorObject<T>

  /**
   * Tests elements until one fails, disposing the cursor on that early exit.
   * @param predicate Receives a value and its zero-based position in this traversal.
   * @returns `true` if all remaining elements pass, including when none remain.
   * @example `[1, 2].values().every((value) => value > 0)` is `true`.
   */
  every(predicate: IndexedCallback<T, Boolean>): Boolean

  /**
   * Lazily yields the elements that pass a test, in source order.
   * @param predicate Receives each input and its zero-based input index, including rejected inputs.
   * @returns A cursor over the accepted elements.
   * @example `[1, 2, 3].values().filter((value) => value > 1).toArray()` produces `[2, 3]`.
   */
  filter(predicate: IndexedCallback<T, Boolean>): IteratorObject<T>

  /**
   * Consumes elements until the first match, then disposes the cursor.
   * @param predicate Receives a value and its zero-based position in this traversal.
   * @returns The first matching value or `undefined` on exhaustion.
   */
  find(predicate: IndexedCallback<T, Boolean>): Optional<T>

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
  flatMap<U, Completion = void>(
    mapper: IndexedCallback<T, Union<Iterable<U, Completion>, Iterator<U, Completion>>>,
  ): IteratorObject<U>

  /**
   * Consumes the remaining elements and calls a visitor in order.
   * @param procedure Receives each value and its zero-based position in this traversal.
   * @returns No value.
   */
  forEach(procedure: IndexedCallback<T, void>): void

  /**
   * Lazily transforms the remaining elements, invoking the mapper when the
   * result cursor is advanced.
   * @typeParam U The mapped element type.
   * @param mapper Receives a value and its zero-based position in this traversal.
   * @returns A cursor yielding mapped values in source order.
   * @example `[1, 2].values().map((value) => value * 2).toArray()` produces `[2, 4]`.
   */
  map<U>(mapper: IndexedCallback<T, U>): IteratorObject<U>

  /**
   * Consumes the remaining elements in order, using the first as the seed.
   * @param reducer Receives the accumulator, next element, and its index,
   * starting at index one for the second element.
   * @returns The final accumulator. With one remaining element, returns
   * that element without invoking the reducer.
   * @trap If there are no remaining elements.
   */
  reduce(reducer: IteratorReducer<T, T>): T

  /**
   * Consumes the remaining elements in order, using an explicit seed.
   * @typeParam A The accumulator type.
   * @param reducer Receives the accumulator, current element, and its zero-based index.
   * @param initialValue The accumulator for the first call.
   * @returns The final accumulator, or `initialValue` when the cursor is exhausted.
   */
  reduce<A>(reducer: IteratorReducer<T, A>, initialValue: A): A

  /**
   * Tests elements until one passes, disposing the cursor on that early exit.
   * @param predicate Receives a value and its zero-based position in this traversal.
   * @returns `true` on the first passing element, otherwise `false`.
   */
  some(predicate: IndexedCallback<T, Boolean>): Boolean

  /**
   * Lazily yields at most the requested number of elements. Advancing the
   * result past its limit releases the source without reading another element.
   * @param limit The maximum count, truncated toward zero. Zero produces an
   * empty cursor and positive infinity imposes no limit.
   * @returns A cursor over the prefix of the remaining elements.
   * @trap If `limit` is `NaN` or its integer conversion is negative.
   * @example `[1, 2, 3].values().take(2).toArray()` produces `[1, 2]`.
   */
  take(limit: Number): IteratorObject<T>

  /**
   * Consumes all remaining elements in order.
   * @returns A new shallow array, empty if the cursor is exhausted.
   */
  toArray(): Array<T>
}

/** The static entry point for creating synchronous cursors with iterator helpers. */
declare const Iterator: IteratorFactory
export { Iterator }

/** Factory methods for the `Iterator` value. */
interface IteratorFactory {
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
  concat<T = never, R = void>(...items: Iterable<T, R>[]): IteratorObject<T>

  /**
   * Adapts a synchronous iterable or cursor to provide iterator helpers.
   * When the input provides both protocols, obtains its iteration cursor.
   * A wrapper releases its underlying cursor if it supports synchronous disposal.
   * @typeParam T The yielded element type.
   * @typeParam R The completion value type, preserved by direct stepping.
   * @param source The iterable or cursor to adapt.
   * @returns The obtained cursor if it already supports iterator helpers,
   * otherwise a wrapper sharing its current traversal position.
   * @example `Iterator.from<Number>(source).take(5).toArray()` collects at most five numbers.
   */
  from<T, R = void>(source: Union<Iterable<T, R>, Iterator<T, R>>): IteratorObject<T, R>

  /**
   * Adapts a string to a synchronous iterator with helper methods.
   * @param source The string to iterate in reading order.
   * @returns A fresh cursor yielding one string per Unicode code point.
   */
  from(source: String): IteratorObject<String>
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
  Done(value: R),
}

/**
 * Callback for an operation that provides a value and an index.
 * @typeParam T The input value type.
 * @typeParam R The callback result type.
 */
interface IndexedCallback<T, R> {
  /**
   * Processes one value at its position in the operation.
   * @param value The input value.
   * @param index The zero-based input position.
   * @returns The result consumed by the calling operation.
   */
  (value: T, index: Number): R
}

/**
 * Callback for operations that also expose the array being visited.
 * @typeParam T The element type.
 * @typeParam R The callback result type.
 * @typeParam Source The receiver type visible to the callback.
 */
interface ArrayCallback<T, R, Source> {
  /**
   * Processes an element at its original index.
   * @param value The element at that index when visited.
   * @param index The zero-based input index.
   * @param array The source array or view.
   * @returns The result consumed by the calling operation.
   */
  (value: T, index: Number, array: Source): R
}

/**
 * Synchronous comparator for array sorting.
 * @typeParam T The type of values being compared.
 */
interface ArrayComparator<T> {
  /**
   * Orders two defined elements. A consistent comparator gives the same
   * result for the same inputs and obeys transitivity.
   * @param left The first element.
   * @param right The second element.
   * @returns A negative number for `left` first, a positive number for
   * `right` first, or zero to treat the pair as equal. `NaN` is treated as zero.
   */
  (left: T, right: T): Number
}

/**
 * Fold callback for array reductions.
 * @typeParam T The element type.
 * @typeParam A The accumulator type.
 * @typeParam Source The receiver type visible to the callback.
 */
interface ArrayReducer<T, A, Source> {
  /**
   * Incorporates an element into the accumulator.
   * @param accumulator The explicit or inferred seed, or the prior callback result.
   * @param value The current element.
   * @param index The original zero-based index of the element.
   * @param array The source array or view.
   * @returns The next accumulator.
   */
  (accumulator: A, value: T, index: Number, array: Source): A
}

/**
 * Fold callback for iterator helpers.
 * @typeParam T The yielded element type.
 * @typeParam A The accumulator type.
 */
interface IteratorReducer<T, A> {
  /**
   * Incorporates the next value into the accumulator.
   * @param accumulator The seed or the prior callback result.
   * @param value The current yielded element.
   * @param index The zero-based index within this reduction's input.
   * @returns The next accumulator.
   */
  (accumulator: A, value: T, index: Number): A
}

/**
 * Callback for synchronous map traversal.
 * @typeParam K The hashable key type.
 * @typeParam V The stored value type.
 * @typeParam Source The map receiver type visible to the callback.
 */
interface MapCallback<K extends Hashable, V, Source> {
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
 * @typeParam K The hashable key type.
 * @typeParam V The value type.
 */
interface MapInitializer<K extends Hashable, V> {
  /**
   * Computes the new entry's value synchronously.
   * @param key The absent key, with numeric negative zero normalized to zero.
   * @returns The value to store.
   */
  (key: K): V
}

/**
 * Callback for synchronous set traversal.
 * @typeParam T The hashable member type.
 * @typeParam Source The set receiver type visible to the callback.
 */
interface SetCallback<T extends Hashable, Source> {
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

/**
 * Element type after expanding an array value by one level. A read-only
 * view can also refer to a sequence with a different runtime identity.
 * @typeParam T The value being copied or expanded.
 */
interface FlattenArrayElement<T> {
  return match (T) {
    Array<infer Element> => Element,
    ReadonlyArray<infer Element> => Union<T, Element>,
    _ => T,
  }
}

/**
 * Element type after flattening at the requested depth.
 * @typeParam T The original element type.
 * @typeParam Depth The depth type. An unknown numeric depth includes all possible levels.
 */
interface FlattenArrayElementAtDepth<T, Depth> {
  return match (Depth) {
    undefined => FlattenArrayElement<T>,
    0 => T,
    1 => FlattenArrayElement<T>,
    _ => ArrayElementAtAnyDepth<T>,
  }
}

/**
 * Union of the element types available at different depths of a nested array.
 * @typeParam T The original element type.
 */
interface ArrayElementAtAnyDepth<T> {
  return match (T) {
    ReadonlyArray<infer Element> => Union<T, ArrayElementAtAnyDepth<Element>>,
    _ => T,
  }
}
