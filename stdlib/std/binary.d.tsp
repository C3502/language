//! Binary standard library module (`std/binary`).
//!
import type { Error, Optional, Union } from "std"
import type { Promise } from "std/async"
import type { Array, Iterable, Iterator, ReadonlyArray } from "std/collections"

/**
 * The backing storage kinds accepted by DataView and typed arrays.
 */
export type ArrayBufferLike = Union<ArrayBuffer, SharedArrayBuffer>

/**
 * Allocation options for a resizable ArrayBuffer or a growable SharedArrayBuffer.
 */
export declare class ArrayBufferOptions {
  /**
   * Supplies a maximum capacity in bytes. Omit it for a fixed-length buffer.
   * @param maxByteLength Maximum byte length, interpreted as an ECMAScript index.
   */
  constructor(maxByteLength?: Number)

  /**
   * Maximum capacity in bytes, or `undefined` for a fixed-length allocation.
   */
  readonly maxByteLength: Optional<Number>
}

/**
 * Contiguous byte storage that can back multiple views. Storage is fixed-length
 * by default. Resizing preserves the prefix and transferring detaches the source.
 * @see https://tc39.es/ecma262/2026/multipage/structured-data.html#sec-arraybuffer-objects
 */
export declare class ArrayBuffer {
  /**
   * Allocates zero-initialized storage.
   * @param length Initial byte count. Defaults to zero.
   * @param options Supplies the maximum byte length for a resizable allocation.
   * @trap A byte count is outside the range of ECMAScript indices, the initial
   * length exceeds the maximum, or the storage cannot be allocated.
   */
  constructor(length?: Number, options?: ArrayBufferOptions)

  /**
   * Current size in bytes. A detached buffer reports zero.
   */
  readonly byteLength: Number

  /**
   * Whether the storage has been detached. Existing views lose access to its bytes.
   */
  readonly detached: Boolean

  /**
   * Maximum size in bytes. Equals `byteLength` for fixed storage and is zero after detachment.
   */
  readonly maxByteLength: Number

  /**
   * Whether the allocation was created with a maximum capacity. Survives detachment.
   */
  readonly resizable: Boolean

  /**
   * Tests whether `arg` is a DataView or typed array, including a detached view.
   * @param arg Any value to test.
   * @returns `true` for views. Buffers themselves produce `false`.
   */
  static isView(arg: unknown): Boolean

  /**
   * Changes this resizable buffer's size. Growing zero-fills new bytes.
   * Shrinking discards the suffix and can put existing fixed-length views out of bounds.
   * @param newLength New byte count, up to `maxByteLength`.
   * @trap The buffer is fixed-length or detached, or the requested size is invalid or unavailable.
   * @example
   * const buffer = new ArrayBuffer(4, new ArrayBufferOptions(16))
   * const view = new Uint8Array(buffer)
   * buffer.resize(8)
   * view.length // 8
   */
  resize(newLength: Number): void

  /**
   * Copies the byte range `[start, end)` into a new fixed-length buffer.
   * Both positions are clamped to the current byte length, with negative values
   * counted from the end. A reversed range produces an empty buffer.
   * @param start Inclusive byte position. Defaults to zero.
   * @param end Exclusive byte position. Defaults to the current byte length.
   * @trap The source is detached or allocation fails.
   */
  slice(start?: Number, end?: Number): ArrayBuffer

  /**
   * Moves the data to a new buffer and detaches this one on success.
   * Resizable storage retains its maximum capacity. The destination contains
   * the old prefix, with zeroes for any bytes beyond the old length.
   * @param newLength Destination byte count. Defaults to the current length.
   * @trap The source is detached or non-transferable, the length is invalid or
   * exceeds the source's resizable capacity, or allocation fails.
   */
  transfer(newLength?: Number): ArrayBuffer

  /**
   * Transfers the prefix to a fixed-length buffer, zero-filling any extension.
   * The old buffer is detached on success.
   * @param newLength Destination byte count. Defaults to the current length.
   * @trap The source is detached or non-transferable, the length is invalid, or allocation fails.
   */
  transferToFixedLength(newLength?: Number): ArrayBuffer
}

/**
 * Contiguous byte storage accepted by the binary views and integer Atomics
 * operations. A growable allocation keeps its existing bytes as it extends.
 * @see https://tc39.es/ecma262/2026/multipage/structured-data.html#sec-sharedarraybuffer-objects
 */
export declare class SharedArrayBuffer {
  /**
   * Allocates zero-initialized shared storage.
   * @param length Initial byte count. Defaults to zero.
   * @param options Supplies the maximum byte length for a growable allocation.
   * @trap A byte count is outside the range of ECMAScript indices, the initial
   * length exceeds the maximum, or the storage cannot be allocated.
   */
  constructor(length?: Number, options?: ArrayBufferOptions)

  /**
   * Current size of the shared storage in bytes.
   */
  readonly byteLength: Number

  /**
   * Whether the allocation was created with a maximum capacity.
   */
  readonly growable: Boolean

  /**
   * Maximum size in bytes. Equals the original size for fixed-length shared storage.
   */
  readonly maxByteLength: Number

  /**
   * Extends growable storage in place and zero-fills the new range.
   * @param newLength Byte count between the current size and `maxByteLength`, inclusive.
   * @trap The allocation is fixed-length, the requested size is outside the
   * permitted range, or the extension is unavailable.
   */
  grow(newLength: Number): void

  /**
   * Copies the byte range `[start, end)` into independent, fixed-length shared storage.
   * Negative positions count from the end. Positions are clamped to the
   * current length and a reversed range is empty.
   * @param start Inclusive byte position. Defaults to zero.
   * @param end Exclusive byte position. Defaults to the current byte length.
   * @trap The destination storage cannot be allocated.
   */
  slice(start?: Number, end?: Number): SharedArrayBuffer
}

/**
 * Common backing storage and byte ranges of DataView and typed arrays.
 */
export declare abstract class ArrayBufferView {
  /**
   * The concrete view constructor supplies the backing storage and range.
   */
  protected constructor()

  /**
   * The original backing buffer, including after detachment.
   */
  readonly buffer: ArrayBufferLike

  /**
   * Current byte count of the view. Invalidated views follow their concrete type's rules.
   */
  readonly byteLength: Number

  /**
   * Byte position of the view relative to its backing buffer.
   */
  readonly byteOffset: Number
}

/**
 * Reads and writes numbers in a byte range with explicit byte order.
 * Unaligned accesses are supported. For multi-byte operations, `littleEndian`
 * defaults to `false` (big-endian). Offsets are relative to the view and use
 * ECMAScript index conversion, which truncates fractions toward zero. Number
 * writes to integer formats store zero for NaN and infinities.
 * Access traps if the view is detached, out of bounds, or the complete value
 * does not fit inside its byte range.
 * @example
 * const packet = new DataView(new ArrayBuffer(4))
 * packet.setUint16(1, 0x1234)
 * packet.getUint16(1, true) // 0x3412
 * @see https://tc39.es/ecma262/2026/multipage/structured-data.html#sec-dataview-objects
 */
export declare class DataView extends ArrayBufferView {
  /**
   * Creates a view over existing bytes. Writes through either reference affect
   * the same storage.
   * @param buffer Backing store for the view.
   * @param byteOffset First byte of the view. Defaults to zero.
   * @param byteLength Fixed view size in bytes. When omitted, the view reaches
   * the end of the buffer and tracks size changes on resizable or growable storage.
   * @trap The buffer is detached or the offset or length lies outside the buffer.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, byteLength?: Number)

  /**
   * Current byte size. Reading it on a detached or out-of-bounds view traps.
   */
  readonly byteLength: Number

  /**
   * Start position in the buffer. Reading it on a detached or out-of-bounds view traps.
   */
  readonly byteOffset: Number

  /**
   * Reads a two's-complement 64-bit integer as a BigInt.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The signed 64-bit integer.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getBigInt64(byteOffset: Number, littleEndian?: Boolean): BigInt

  /**
   * Reads an unsigned 64-bit integer as a BigInt.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The unsigned 64-bit integer.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getBigUint64(byteOffset: Number, littleEndian?: Boolean): BigInt

  /**
   * Reads an IEEE 754 binary16 value as a Number.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The decoded binary16 value.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getFloat16(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads an IEEE 754 binary32 value as a Number.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The decoded binary32 value.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getFloat32(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads an IEEE 754 binary64 value.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The decoded binary64 value.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getFloat64(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads one byte as a signed integer.
   * @param byteOffset Offset within the view.
   * @returns A value in the range −128 to 127.
   * @trap The view is detached or out of bounds, or the byte does not fit.
   */
  getInt8(byteOffset: Number): Number

  /**
   * Reads two bytes as a signed integer.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns A value in the range −32,768 to 32,767.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getInt16(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads four bytes as a signed 32-bit integer.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The decoded signed integer.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getInt32(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads one byte as an unsigned integer.
   * @param byteOffset Offset within the view.
   * @returns A value in the range 0 through 255.
   * @trap The view is detached or out of bounds, or the byte does not fit.
   */
  getUint8(byteOffset: Number): Number

  /**
   * Reads two bytes as an unsigned integer.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns A value in the range 0 through 65,535.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getUint16(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Reads four bytes as an unsigned 32-bit integer.
   * @param byteOffset Offset within the view.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @returns The decoded unsigned integer.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  getUint32(byteOffset: Number, littleEndian?: Boolean): Number

  /**
   * Writes the low 64 bits of `value` in two's-complement form.
   * @param byteOffset Offset within the view.
   * @param value Integer whose low 64 bits are stored.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setBigInt64(byteOffset: Number, value: BigInt, littleEndian?: Boolean): void

  /**
   * Writes `value` modulo 2^64 as an unsigned integer.
   * @param byteOffset Offset within the view.
   * @param value Integer reduced modulo 2^64 before storage.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setBigUint64(byteOffset: Number, value: BigInt, littleEndian?: Boolean): void

  /**
   * Writes `value` as IEEE 754 binary16 using round-to-nearest, ties-to-even.
   * @param byteOffset Offset within the view.
   * @param value Number to encode.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setFloat16(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes `value` as IEEE 754 binary32 using round-to-nearest, ties-to-even.
   * @param byteOffset Offset within the view.
   * @param value Number to encode.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setFloat32(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes `value` in IEEE 754 binary64 format.
   * @param byteOffset Offset within the view.
   * @param value Number to encode.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setFloat64(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes one signed byte after truncating and wrapping `value` modulo 256.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the signed-byte format.
   * @trap The view is detached or out of bounds, or the byte does not fit.
   */
  setInt8(byteOffset: Number, value: Number): void

  /**
   * Writes two signed bytes after truncating and wrapping `value` modulo 2^16.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the signed 16-bit format.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setInt16(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes four signed bytes after truncating and wrapping `value` modulo 2^32.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the signed 32-bit format.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setInt32(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes one unsigned byte after truncating and wrapping `value` modulo 256.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the unsigned-byte format.
   * @trap The view is detached or out of bounds, or the byte does not fit.
   */
  setUint8(byteOffset: Number, value: Number): void

  /**
   * Writes two unsigned bytes after truncating and wrapping `value` modulo 2^16.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the unsigned 16-bit format.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setUint16(byteOffset: Number, value: Number, littleEndian?: Boolean): void

  /**
   * Writes four unsigned bytes after truncating and wrapping `value` modulo 2^32.
   * @param byteOffset Offset within the view.
   * @param value Number converted to the unsigned 32-bit format.
   * @param littleEndian Whether to use little-endian order. Defaults to big-endian.
   * @trap The view is detached, out of bounds, or the complete value does not fit.
   */
  setUint32(byteOffset: Number, value: Number, littleEndian?: Boolean): void
}

/**
 * Both numeric categories accepted by typed-array storage.
 */
export type TypedArrayElement = Union<Number, BigInt>

/**
 * A sequence readable by integer index.
 * @typeParam Element The type of each element.
 */
export interface ArrayLike<Element> {
  /**
   * Number of elements to copy, starting at index zero.
   */
  readonly length: Number

  /**
   * Reads the element at a zero-based index less than `length`.
   * @param index Zero-based element position.
   */
  readonly [index: Number]: Element
}

/**
 * Indexed inputs supported by the typed-array `set` method.
 * @typeParam Element The source element type.
 */
export type TypedArraySetSource<Element> = Union<ArrayLike<Element>, Union<Array<Element>, ReadonlyArray<Element>>>

/**
 * Sources supported by typed-array copy constructors and `from` factories.
 * An iterable source is consumed in iteration order. An indexed source is
 * read in order from zero up to its length.
 * @typeParam Element The element type before storage conversion.
 */
export type TypedArraySource<Element> = Union<TypedArraySetSource<Element>, Iterable<Element>>

/**
 * Maps a source element to the value stored by a typed-array `from` factory.
 * @typeParam Input Element yielded by the source.
 * @typeParam Output Element type of the destination.
 */
export interface TypedArrayFromMapper<Input, Output> {
  /**
   * Maps one value from the source before storage conversion.
   * @param value The current source element.
   * @param index Destination index, starting at zero.
   * @returns Value to convert to the destination's storage format.
   */
  (value: Input, index: Number): Output
}

/**
 * Visits an element and its position in a typed array.
 * @typeParam Element Element type of the array.
 * @typeParam View Type of the visited array.
 * @typeParam Result Callback result, such as a mapped value or a Boolean predicate.
 */
export interface TypedArrayCallback<Element, View, Result> {
  /**
   * Receives the value, position, and receiver of the visit.
   * @param value Value at the time of the visit. It can be `undefined` if an
   * earlier callback detached or shrank the backing buffer.
   * @param index Zero-based element position.
   * @param array The receiver of the array method.
   * @returns The result consumed by the enclosing array operation.
   */
  (value: Optional<Element>, index: Number, array: View): Result
}

/**
 * Combines a running result with one element.
 * @typeParam Element Element type of the array.
 * @typeParam View Type of the visited array.
 * @typeParam Accumulator Type of the initial and final result.
 */
export interface TypedArrayReducer<Element, View, Accumulator> {
  /**
   * Produces the next accumulator from the previous result and a visited element.
   * @param accumulator Result of the previous call, or the initial value.
   * @param value Current element. It can be `undefined` if an earlier
   * callback detached or shrank the backing buffer.
   * @param index Zero-based element position.
   * @param array The receiver of `reduce` or `reduceRight`.
   * @returns The accumulator for the next step.
   */
  (accumulator: Accumulator, value: Optional<Element>, index: Number, array: View): Accumulator
}

/**
 * Defines an element ordering for a typed-array sort.
 * @typeParam Element Element type of the sorted array.
 */
export interface TypedArrayComparator<Element> {
  /**
   * Reports the intended order of two stored values.
   * @param left First value to compare.
   * @param right Second value to compare.
   * @returns A negative value for ascending order, a positive value for
   * descending order, or zero for equivalent values. NaN is treated as zero.
   */
  (left: Element, right: Element): Number
}

/**
 * Cursor over typed-array indices, elements, or index and element pairs.
 * Its iterable protocol returns the cursor itself. Iteration reads the live
 * view and ends when the next index reaches its current length. Advancing an
 * active cursor traps if the view becomes detached or out of bounds.
 * @typeParam Item Value yielded by each step.
 */
export interface TypedArrayIterator<Item> extends Iterator<Item>, Iterable<Item> {}

/**
 * Common instance operations on contiguous, homogeneous views. Multi-byte
 * elements use the platform's byte order. Use DataView for explicit byte order.
 * @typeParam Element Number or BigInt, according to the element format.
 * @typeParam View The concrete typed-array kind returned by view and copy operations.
 * @remarks
 * Allocating by element count creates zero-filled storage. Copy construction
 * and `from` allocate independent storage and convert each value to the
 * destination format. The buffer constructor instead aliases existing bytes
 * and requires an offset aligned to `BYTES_PER_ELEMENT`. Omit its element
 * count to use the remaining bytes, or to track the length of resizable or
 * growable backing storage. A fixed buffer must have a whole number of
 * remaining elements when the element count is omitted. Allocation and view
 * constructors trap for an invalid length or offset, detached backing
 * storage, or failed allocation.
 *
 * Integer Number formats truncate finite fractions toward zero and wrap to the
 * element width. NaN and infinities store zero in these formats.
 * Uint8ClampedArray and floating-point arrays use their own conversions.
 * Unless a member specifies another result, a detached or out-of-bounds
 * receiver traps when used by an instance method.
 * @see https://tc39.es/ecma262/2026/multipage/indexed-collections.html#sec-typedarray-objects
 */
export declare abstract class TypedArray<Element extends TypedArrayElement, View extends ArrayBufferView>
    extends ArrayBufferView implements ArrayLike<Element>, Iterable<Element> {
  /**
   * Concrete views choose an element width and backing storage.
   */
  protected constructor()

  /**
   * Width in bytes of one element of this view.
   */
  readonly BYTES_PER_ELEMENT: Number

  /**
   * Current size in bytes. Reports zero if detached or out of bounds.
   */
  readonly byteLength: Number

  /**
   * Start position in the backing buffer. Reports zero if detached or out of bounds.
   */
  readonly byteOffset: Number

  /**
   * Current number of elements. Reports zero if detached or out of bounds.
   */
  readonly length: Number

  /**
   * Direct access requires a finite integer from zero through `length - 1`.
   * Invalid direct accesses trap. Writes convert the value to the element format.
   * Use `at` for an optional read or a position relative to the end.
   * @param index Zero-based element position.
   */
  [index: Number]: Element

  /**
   * Reads one element. Finite fractional indices are truncated toward zero
   * and negative indices count back from the end.
   * @param index Element position, with `-1` referring to the final element.
   * @returns The element or `undefined` if the position is outside the view.
   */
  at(index: Number): Optional<Element>

  /**
   * Copies a range within the view, handling overlap as if the source were saved first.
   * Relative positions are clamped to the view. The copy stops at its end.
   * @param target Destination start index.
   * @param start Inclusive source start index.
   * @param end Exclusive source end index. Defaults to `length`.
   * @returns This view after the copy.
   */
  copyWithin(target: Number, start: Number, end?: Number): View

  /**
   * Creates an iterator over `[index, value]` pairs in ascending index order.
   */
  entries(): TypedArrayIterator<[index: Number, value: Element]>

  /**
   * Tests elements in ascending order, stopping at the first `false` result.
   * @param predicate Test applied to each element.
   * @returns `true` if all elements pass, including for an empty view.
   */
  every(predicate: TypedArrayCallback<Element, View, Boolean>): Boolean

  /**
   * Writes one converted value over the range `[start, end)`.
   * Negative positions count from the end. Both endpoints are clamped.
   * @param value Value to store in each selected element.
   * @param start First element to modify. Defaults to zero.
   * @param end Exclusive final position. Defaults to `length`.
   * @returns This view after filling the range.
   */
  fill(value: Element, start?: Number, end?: Number): View

  /**
   * Collects elements whose predicate returns `true` in ascending index order.
   * @param predicate Test applied to each element.
   * @returns A new typed array with independent storage, possibly empty.
   */
  filter(predicate: TypedArrayCallback<Element, View, Boolean>): View

  /**
   * Returns the first element accepted by `predicate`.
   * @param predicate Receives the value, index, and receiver for each visit.
   * @returns The first accepted element, or `undefined` if none is accepted.
   */
  find(predicate: TypedArrayCallback<Element, View, Boolean>): Optional<Element>

  /**
   * Returns the first index accepted by `predicate`.
   * @param predicate Receives the value, index, and receiver for each visit.
   * @returns The first accepted index, or `-1` if none is accepted.
   */
  findIndex(predicate: TypedArrayCallback<Element, View, Boolean>): Number

  /**
   * Tests elements from the end and returns the first accepted value.
   * @param predicate Receives the value, index, and receiver for each visit.
   * @returns The last accepted element in index order, or `undefined`.
   */
  findLast(predicate: TypedArrayCallback<Element, View, Boolean>): Optional<Element>

  /**
   * Tests elements from the end and returns the first accepted index.
   * @param predicate Receives the value, index, and receiver for each visit.
   * @returns The highest accepted index, or `-1` if none is accepted.
   */
  findLastIndex(predicate: TypedArrayCallback<Element, View, Boolean>): Number

  /**
   * Invokes `callback` for each index in ascending order.
   * @param callback Receives the value, index, and receiver for each visit.
   * @returns `void`. Callback results are discarded.
   */
  forEach(callback: TypedArrayCallback<Element, View, void>): void

  /**
   * Searches using SameValueZero, so NaN matches itself and signed zeroes match.
   * @param searchElement Value to find.
   * @param fromIndex Start position. Defaults to zero. Negative values count
   * from the end and a start at or above `length` yields `false`.
   */
  includes(searchElement: Element, fromIndex?: Number): Boolean

  /**
   * Searches forward using strict equality, so NaN never matches.
   * @param searchElement Value to find.
   * @param fromIndex Start position. Defaults to zero. Negative values count from the end.
   * @returns First matching index, or `-1`.
   */
  indexOf(searchElement: Element, fromIndex?: Number): Number

  /**
   * Implements the TSP iteration protocol by returning a fresh values cursor.
   */
  iterator(): Iterator<Element>

  /**
   * Converts elements to text and joins them in element order.
   * @param separator Text between adjacent values. Defaults to `","`.
   * @returns The joined string, or the empty string for an empty view.
   */
  join(separator?: String): String

  /**
   * Creates an iterator over the view's zero-based indices in ascending order.
   */
  keys(): TypedArrayIterator<Number>

  /**
   * Searches backward using strict equality, so NaN never matches.
   * @param searchElement Value to find.
   * @param fromIndex Inclusive starting position. Omission starts at the last
   * element. Passing `undefined` explicitly starts at zero. Negative values
   * count from the end, and a value before the first element yields `-1`.
   * @returns Last matching index at or before the start, or `-1`.
   */
  lastIndexOf(searchElement: Element, fromIndex?: Number): Number

  /**
   * Transforms elements in ascending index order into a fresh array of the same kind.
   * @param callback Produces a value for each index, converted to the
   * destination's element format.
   * @returns A view with independent storage.
   * @example
   * const bytes = new Uint8Array([100, 150])
   * const doubled = bytes.map((value, index, array) => (value ?? 0) * 2)
   * doubled.join() // "200,44"
   */
  map(callback: TypedArrayCallback<Element, View, Element>): View

  /**
   * Folds from left to right, using the first element as the initial result.
   * @param callback Combines the accumulator and the next element.
   * @trap The view is empty.
   */
  reduce(callback: TypedArrayReducer<Element, View, Element>): Element

  /**
   * Folds from left to right with an explicit initial accumulator.
   * @typeParam Accumulator Type of the initial and final result.
   * @param callback Combines the accumulator and the next element.
   * @param initialValue Value returned unchanged for an empty view.
   */
  reduce<Accumulator>(callback: TypedArrayReducer<Element, View, Accumulator>, initialValue: Accumulator): Accumulator

  /**
   * Folds from right to left, using the last element as the initial result.
   * @param callback Combines the accumulator and the preceding element.
   * @trap The view is empty.
   */
  reduceRight(callback: TypedArrayReducer<Element, View, Element>): Element

  /**
   * Folds from right to left with an explicit initial accumulator.
   * @typeParam Accumulator Type of the initial and final result.
   * @param callback Combines the accumulator and the preceding element.
   * @param initialValue Value returned unchanged for an empty view.
   */
  reduceRight<Accumulator>(callback: TypedArrayReducer<Element, View, Accumulator>, initialValue: Accumulator): Accumulator

  /**
   * Reverses the order of elements in place and returns this view.
   */
  reverse(): View

  /**
   * Copies indexed elements into this view. Overlapping typed-array views are
   * handled as if the source elements were saved before the writes.
   * @param source Indexed sequence of values to convert and write.
   * @param offset First destination element. Defaults to zero.
   * @trap The offset is negative, the source does not fit, or a required view is invalid.
   * @example
   * const bytes = new Uint8Array([1, 2, 3, 4])
   * bytes.set(bytes.subarray(0, 3), 1)
   * bytes.join() // "1,1,2,3"
   */
  set(source: TypedArraySetSource<Element>, offset?: Number): void

  /**
   * Copies the element range `[start, end)` into independent storage.
   * Negative indices count from the end and both endpoints are clamped.
   * @param start Inclusive first element. Defaults to zero.
   * @param end Exclusive final position. Defaults to `length`.
   * @returns A new array of the same kind. Empty and reversed ranges yield an empty array.
   */
  slice(start?: Number, end?: Number): View

  /**
   * Tests elements in ascending order, stopping at the first `true` result.
   * @param predicate Test applied to each element.
   * @returns Whether any element passed. An empty view yields `false`.
   */
  some(predicate: TypedArrayCallback<Element, View, Boolean>): Boolean

  /**
   * Stably sorts this view in place and returns it. The default is numeric
   * ascending order, with negative zero preceding positive zero and NaN last.
   * @param comparator Optional alternate ordering. Equal values retain their relative order.
   */
  sort(comparator?: TypedArrayComparator<Element>): View

  /**
   * Creates a new view over the same bytes for the element range `[begin, end)`.
   * Negative indices count from the end and both endpoints are clamped.
   * @param begin Inclusive first element. Defaults to zero.
   * @param end Exclusive final position. Omit it to preserve length tracking
   * on a length-tracking view of resizable or growable storage.
   * @returns A view of the same element kind. An out-of-bounds fixed-length
   * receiver supplies an empty range when its starting byte is still valid.
   * @trap The buffer is detached or the resulting byte range cannot form a view.
   */
  subarray(begin?: Number, end?: Number): View

  /**
   * Formats elements using the runtime's default locale and joins them using its locale separator.
   */
  toLocaleString(): String

  /**
   * Returns a new array in reverse order, leaving the original bytes unchanged.
   */
  toReversed(): View

  /**
   * Returns a new stably sorted array, leaving the original bytes unchanged.
   * @param comparator Optional alternate ordering. Defaults to the ordering of `sort()`.
   */
  toSorted(comparator?: TypedArrayComparator<Element>): View

  /**
   * Joins the element strings with commas, like `join()`. An empty view gives an empty string.
   */
  toString(): String

  /**
   * Creates a fresh iterator over element values in ascending index order.
   */
  values(): TypedArrayIterator<Element>

  /**
   * Copies the view to a fresh typed array and replaces one element in the copy.
   * @param index Element to replace. Negative positions count from the end.
   * @param value Replacement, converted to the view's element format.
   * @trap The position is outside the view.
   */
  with(index: Number, value: Element): View
}

/**
 * Signed 8-bit integer elements in the range −128 to 127.
 */
export declare class Int8Array extends TypedArray<Number, Int8Array> {
  /**
   * Storage width of one signed byte.
   */
  static readonly BYTES_PER_ELEMENT: 1

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 1

  /**
   * Allocates `length` zeroed elements. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at `byteOffset`, with the remainder used when length is omitted.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached, the offset or length is out of range, or
   * the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage using signed-byte conversion.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing a signed-byte conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Int8Array

  /**
   * Maps an array's values in order and stores them as signed bytes in a new array.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed-byte conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int8Array

  /**
   * Maps each iterable or indexed source value and stores the result as a signed byte.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed-byte conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int8Array

  /**
   * Allocates a new array with one signed byte for each argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Int8Array
}

/**
 * The ordinary Base64 alphabet or its URL-safe variant using `-` and `_`.
 */
export type Base64Alphabet = Union<"base64", "base64url">

/**
 * How to handle the final Base64 quartet. `loose` accepts two or three final
 * symbols without padding and ignores unused bits. `strict` requires padding
 * where needed and zero unused bits. `stop-before-partial` leaves an unfinished
 * final quartet unread and still accepts properly padded input.
 */
export type Base64LastChunkHandling = Union<"loose", Union<"strict", "stop-before-partial">>

/**
 * Options shared by the two Uint8Array Base64 decoding operations.
 */
export declare class Uint8ArrayFromBase64Options {
  /**
   * Configures the alphabet and final quartet validation.
   * @param alphabet Accepted alphabet. Defaults to `"base64"`.
   * @param lastChunkHandling Final quartet policy. Defaults to `"loose"`.
   */
  constructor(alphabet?: Base64Alphabet, lastChunkHandling?: Base64LastChunkHandling)

  /**
   * Accepted alphabet for the input text.
   */
  readonly alphabet: Base64Alphabet

  /**
   * Controls padding and unused-bit checks on the final quartet.
   */
  readonly lastChunkHandling: Base64LastChunkHandling
}

/**
 * Options for turning bytes into Base64 text.
 */
export declare class Uint8ArrayToBase64Options {
  /**
   * Configures the generated text.
   * @param alphabet Output alphabet. Defaults to `"base64"`.
   * @param omitPadding Whether to omit trailing `=` characters. Defaults to `false`.
   */
  constructor(alphabet?: Base64Alphabet, omitPadding?: Boolean)

  /**
   * Alphabet used for the encoded text.
   */
  readonly alphabet: Base64Alphabet

  /**
   * Whether trailing padding characters are omitted.
   */
  readonly omitPadding: Boolean
}

/**
 * Progress of a bounded decode into an existing Uint8Array.
 */
export interface Uint8ArrayDecodeResult {
  /**
   * Number of UTF-16 code units consumed. Resume at this offset into the original string.
   */
  readonly read: Number

  /**
   * Number of decoded bytes written at the start of the destination view.
   */
  readonly written: Number
}

/**
 * Unsigned byte elements in the range 0 to 255. Also supports conversion
 * between bytes and Base64 or hexadecimal text.
 * @see https://tc39.es/ecma262/2026/multipage/indexed-collections.html#sec-uint8array-objects
 */
export declare class Uint8Array extends TypedArray<Number, Uint8Array> {
  /**
   * Storage width of one unsigned byte.
   */
  static readonly BYTES_PER_ELEMENT: 1

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 1

  /**
   * Allocates `length` zeroed bytes. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` bytes starting at `byteOffset`, with the remainder used when length is omitted.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached, the offset or length is out of range, or
   * the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage, wrapping each value modulo 256.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing an unsigned-byte conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Uint8Array

  /**
   * Maps the source array's elements in order and stores the resulting bytes in a new array.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned-byte conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint8Array

  /**
   * Maps each iterable or indexed source value and wraps the result to an unsigned byte.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned-byte conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint8Array

  /**
   * Allocates a new array with one unsigned byte for each argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Uint8Array

  /**
   * Decodes Base64 text into a new byte array. ASCII whitespace is ignored.
   * @param string Input using the selected alphabet.
   * @param options Alphabet and final quartet policy. Defaults to standard Base64 in loose mode.
   * @returns A promise for the decoded bytes.
   * @rejects Error The text has an invalid character, length, padding, or unused bits under the selected policy.
   * @example
   * const bytes = await Uint8Array.fromBase64("SGk=")
   * bytes.toHex() // "4869"
   */
  static fromBase64(string: String, options?: Uint8ArrayFromBase64Options): Promise<Uint8Array, Error>

  /**
   * Decodes pairs of ASCII hex digits into fresh byte storage.
   * @param string Even-length hex text. Both letter cases are accepted.
   * @returns A promise for the decoded bytes.
   * @rejects Error The input has odd length or contains a non-hex character, including whitespace.
   */
  static fromHex(string: String): Promise<Uint8Array, Error>

  /**
   * Decodes Base64 into the beginning of this view, stopping before a quartet
   * whose decoded bytes would exceed capacity. The unconsumed suffix may be
   * unvalidated. Bytes outside the written prefix retain their values.
   * @param string Input using the selected alphabet. ASCII whitespace is ignored.
   * @param options Alphabet and final quartet policy. Defaults to standard Base64 in loose mode.
   * @returns A promise for the input code units consumed and output bytes written.
   * @rejects Error The portion processed contains invalid Base64. Bytes
   * successfully decoded before the error remain written.
   */
  setFromBase64(string: String, options?: Uint8ArrayFromBase64Options): Promise<Uint8ArrayDecodeResult, Error>

  /**
   * Decodes pairs of hex digits into the beginning of this view, up to capacity.
   * @param string Even-length hex text without whitespace.
   * @returns A promise for the code units read and bytes written. Each written
   * byte accounts for two code units.
   * @rejects Error Odd input length, detected before writing, or an invalid
   * digit in the processed prefix. Bytes written before an invalid digit remain.
   */
  setFromHex(string: String): Promise<Uint8ArrayDecodeResult, Error>

  /**
   * Encodes the bytes in this view as Base64 with no line breaks.
   * @param options Defaults to the standard alphabet with padding.
   * @returns The encoded text, or the empty string if this view is empty.
   */
  toBase64(options?: Uint8ArrayToBase64Options): String

  /**
   * Encodes the view as two lowercase hexadecimal digits per byte, with no separators.
   */
  toHex(): String
}

/**
 * Unsigned byte elements with saturating conversion. Values below zero become
 * zero, values above 255 become 255, and NaN becomes zero. Fractions round to
 * the nearest integer, with ties going to the even integer.
 */
export declare class Uint8ClampedArray extends TypedArray<Number, Uint8ClampedArray> {
  /**
   * Storage width of one clamped byte.
   */
  static readonly BYTES_PER_ELEMENT: 1

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 1

  /**
   * Allocates `length` zeroed bytes. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` bytes starting at `byteOffset`, with the remainder used when length is omitted.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached, the offset or length is out of range, or
   * the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies and clamps the values in `source` into independent storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and clamps each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the clamped conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Uint8ClampedArray

  /**
   * Maps the source array's elements in order, then clamps each result to a byte.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped clamped-byte conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint8ClampedArray

  /**
   * Maps and clamps each iterable or indexed source value into a new array.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped clamped-byte conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint8ClampedArray

  /**
   * Allocates a new array with one clamped byte for each argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Uint8ClampedArray
}

/**
 * Signed 16-bit integer elements in the range −32,768 to 32,767.
 */
export declare class Int16Array extends TypedArray<Number, Int16Array> {
  /**
   * Storage width of one signed 16-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 2

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 2

  /**
   * Allocates `length` zeroed elements. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an even `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Even byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage using signed 16-bit conversion.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the signed 16-bit conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Int16Array

  /**
   * Maps the source array's elements in order, converting the results to signed 16-bit values.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed 16-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int16Array

  /**
   * Maps iterable or indexed source values into independent signed 16-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed 16-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int16Array

  /**
   * Allocates a new array with one signed 16-bit element per argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Int16Array
}

/**
 * Unsigned 16-bit integer elements in the range 0 to 65,535.
 */
export declare class Uint16Array extends TypedArray<Number, Uint16Array> {
  /**
   * Storage width of one unsigned 16-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 2

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 2

  /**
   * Allocates `length` zeroed elements. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an even `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Even byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage, wrapping each value modulo 2^16.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the unsigned 16-bit conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Uint16Array

  /**
   * Maps the source array's elements in order, converting the results to unsigned 16-bit values.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned 16-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint16Array

  /**
   * Maps iterable or indexed source values into independent unsigned 16-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned 16-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint16Array

  /**
   * Allocates a new array with one unsigned 16-bit element per argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Uint16Array
}

/**
 * Signed 32-bit integer elements in the range −2^31 through 2^31 − 1.
 */
export declare class Int32Array extends TypedArray<Number, Int32Array> {
  /**
   * Storage width of one signed 32-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 4

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 4

  /**
   * Allocates `length` zeroed elements. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at a four-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of four. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage using signed 32-bit conversion.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the signed 32-bit conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Int32Array

  /**
   * Maps the source array's elements in order, converting the results to signed 32-bit values.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed 32-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int32Array

  /**
   * Maps iterable or indexed source values into independent signed 32-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped signed 32-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Int32Array

  /**
   * Allocates a new array with one signed 32-bit element per argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Int32Array
}

/**
 * Unsigned 32-bit integer elements in the range 0 through 2^32 − 1.
 */
export declare class Uint32Array extends TypedArray<Number, Uint32Array> {
  /**
   * Storage width of one unsigned 32-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 4

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 4

  /**
   * Allocates `length` zeroed elements. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at a four-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of four. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` into independent storage, wrapping each value modulo 2^32.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and converts each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the unsigned 32-bit conversion of each source value.
   */
  static from(source: TypedArraySource<Number>): Uint32Array

  /**
   * Maps the source array's elements in order, converting the results to unsigned 32-bit values.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned 32-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint32Array

  /**
   * Maps iterable or indexed source values into independent unsigned 32-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped unsigned 32-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Uint32Array

  /**
   * Allocates a new array with one unsigned 32-bit element per argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Uint32Array
}

/**
 * IEEE 754 binary16 elements exposed as Number values. Writes round to the
 * nearest representable value, with ties to even. The format supports signed
 * zero, infinities and NaN, and its largest finite magnitude is 65,504.
 */
export declare class Float16Array extends TypedArray<Number, Float16Array> {
  /**
   * Storage width of one binary16 element.
   */
  static readonly BYTES_PER_ELEMENT: 2

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 2

  /**
   * Allocates `length` elements initialized to positive zero. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an even `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Even byte position in `buffer`. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies and rounds `source` values to binary16 in independent storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and rounds each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the source values rounded to binary16.
   */
  static from(source: TypedArraySource<Number>): Float16Array

  /**
   * Maps the source array's elements in order, rounding each result to binary16.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary16 conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float16Array

  /**
   * Maps iterable or indexed source values into independent binary16 storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary16 conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float16Array

  /**
   * Allocates a binary16 array with one rounded element per argument in `items`.
   * @param items Values rounded in argument order.
   * @returns A new array containing the rounded arguments.
   */
  static of(...items: Array<Number>): Float16Array
}

/**
 * IEEE 754 binary32 elements exposed as Number values. Writes round to the
 * nearest representable value, with ties to even.
 */
export declare class Float32Array extends TypedArray<Number, Float32Array> {
  /**
   * Storage width of one binary32 element.
   */
  static readonly BYTES_PER_ELEMENT: 4

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 4

  /**
   * Allocates `length` elements initialized to positive zero. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at a four-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of four. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies and rounds the values in `source` to binary32 in independent storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies and rounds each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the source values rounded to binary32.
   */
  static from(source: TypedArraySource<Number>): Float32Array

  /**
   * Maps the source array's elements in order, rounding each result to binary32.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary32 conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float32Array

  /**
   * Maps iterable or indexed source values into independent binary32 storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary32 conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float32Array

  /**
   * Allocates a binary32 array with one rounded element per argument in `items`.
   * @param items Values rounded in argument order.
   * @returns A new array containing the rounded arguments.
   */
  static of(...items: Array<Number>): Float32Array
}

/**
 * IEEE 754 binary64 elements exposed as Number values.
 */
export declare class Float64Array extends TypedArray<Number, Float64Array> {
  /**
   * Storage width of one binary64 element.
   */
  static readonly BYTES_PER_ELEMENT: 8

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 8

  /**
   * Allocates `length` elements initialized to positive zero. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an eight-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of eight. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies `source` values into independent binary64 storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<Number>)

  /**
   * Copies each source value into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the source values in binary64 format.
   */
  static from(source: TypedArraySource<Number>): Float64Array

  /**
   * Maps the source array's elements in order and stores each result as a binary64 value.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary64 conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float64Array

  /**
   * Maps iterable or indexed source values into independent binary64 storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to the stored element.
   * @returns A new array with the mapped binary64 conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, Number>): Float64Array

  /**
   * Allocates a binary64 array with one element per argument in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<Number>): Float64Array
}

/**
 * Signed 64-bit BigInt elements in the range −2^63 through 2^63 − 1.
 * Writes retain the low 64 bits and use two's-complement interpretation.
 */
export declare class BigInt64Array extends TypedArray<BigInt, BigInt64Array> {
  /**
   * Storage width of one signed 64-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 8

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 8

  /**
   * Allocates `length` elements initialized to `0n`. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an eight-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of eight. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies BigInt values from `source` into independent signed 64-bit storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<BigInt>)

  /**
   * Copies and converts each source BigInt into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the signed 64-bit conversion of each source BigInt.
   */
  static from(source: TypedArraySource<BigInt>): BigInt64Array

  /**
   * Maps the source array's elements in order to BigInt and then converts them to signed 64-bit values.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to a BigInt element.
   * @returns A new array with the mapped signed 64-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, BigInt>): BigInt64Array

  /**
   * Maps iterable or indexed source values to BigInt for independent signed 64-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to a BigInt element.
   * @returns A new array with the mapped signed 64-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, BigInt>): BigInt64Array

  /**
   * Allocates a new array with one signed 64-bit element per BigInt in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<BigInt>): BigInt64Array
}

/**
 * Unsigned 64-bit BigInt elements in the range 0 through 2^64 − 1.
 * Writes reduce values modulo 2^64, including negative inputs.
 */
export declare class BigUint64Array extends TypedArray<BigInt, BigUint64Array> {
  /**
   * Storage width of one unsigned 64-bit element.
   */
  static readonly BYTES_PER_ELEMENT: 8

  /**
   * Width of each element in this view, in bytes.
   */
  readonly BYTES_PER_ELEMENT: 8

  /**
   * Allocates `length` elements initialized to `0n`. Defaults to an empty array.
   * @param length Element count. Defaults to zero.
   * @trap The length is invalid or storage cannot be allocated.
   */
  constructor(length?: Number)

  /**
   * Views `length` elements at an eight-byte-aligned `byteOffset`.
   * @param buffer Backing storage aliased by the new view.
   * @param byteOffset Byte position in `buffer`, a multiple of eight. Defaults to zero.
   * @param length Fixed element count. Omit to use the remaining range and
   * track the length of a resizable or growable buffer.
   * @trap The buffer is detached or invalid, the offset is unaligned or out of range,
   * the length is invalid, or the view cannot be created.
   */
  constructor(buffer: ArrayBufferLike, byteOffset?: Number, length?: Number)

  /**
   * Copies BigInt values from `source` into independent unsigned 64-bit storage.
   * @param source Iterable or indexed source read in order.
   */
  constructor(source: TypedArraySource<BigInt>)

  /**
   * Copies and converts each source BigInt into a new array.
   * @param source Iterable or indexed source read in order.
   * @returns A new array containing the unsigned 64-bit conversion of each source BigInt.
   */
  static from(source: TypedArraySource<BigInt>): BigUint64Array

  /**
   * Maps the source array's elements in order to BigInt and then reduces them modulo 2^64.
   * @typeParam Input Source element type.
   * @param source Values to read in ascending index order.
   * @param mapper Converts each source value and index to a BigInt element.
   * @returns A new array with the mapped unsigned 64-bit conversions.
   */
  static from<Input>(source: Array<Input>, mapper: TypedArrayFromMapper<Input, BigInt>): BigUint64Array

  /**
   * Maps iterable or indexed source values to BigInt for independent unsigned 64-bit storage.
   * @typeParam Input Source element type.
   * @param source Iterable or indexed source read in order.
   * @param mapper Converts each source value and index to a BigInt element.
   * @returns A new array with the mapped unsigned 64-bit conversions.
   */
  static from<Input>(source: TypedArraySource<Input>, mapper: TypedArrayFromMapper<Input, BigInt>): BigUint64Array

  /**
   * Allocates a new array with one unsigned 64-bit element per BigInt in `items`.
   * @param items Values converted in argument order.
   * @returns A new array containing the converted arguments.
   */
  static of(...items: Array<BigInt>): BigUint64Array
}

/**
 * Unclamped integer views whose atomic operations use Number operands and results.
 */
export type AtomicNumberArray = Union<Int8Array, Union<Uint8Array, Union<Int16Array, Union<Uint16Array, Union<Int32Array, Uint32Array>>>>>

/**
 * Integer views whose atomic operations use BigInt operands and results.
 */
export type AtomicBigIntArray = Union<BigInt64Array, BigUint64Array>

/**
 * Non-waiting operations on integer cells of typed arrays over either backing
 * buffer kind. `index` is a zero-based element position, converted as an
 * ECMAScript index. All indexed operations trap for an invalid index, a
 * detached buffer, or an out-of-bounds view.
 *
 * Operands are converted to the cell's bit width before arithmetic, bitwise
 * operations and comparison. Results representing a cell use its signed or
 * unsigned interpretation. Each read-modify-write is a single atomic update
 * of the addressed cell.
 * @see https://tc39.es/ecma262/2026/multipage/structured-data.html#sec-atomics-object
 */
export declare class Atomics {
  /**
   * Keeps the operations on the static side.
   */
  private constructor()

  /**
   * Adds to a Number cell and wraps the result to the cell width.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Addend converted to the cell format.
   * @returns The previous cell value.
   */
  static add(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Adds to a BigInt cell modulo 2^64.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Addend reduced modulo 2^64.
   * @returns The previous cell value.
   */
  static add(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Applies bitwise AND to a Number cell.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Mask converted to the cell format.
   * @returns The previous cell value.
   */
  static and(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Applies bitwise AND with the low 64 bits of a BigInt.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Mask whose low 64 bits are used.
   * @returns The previous cell value.
   */
  static and(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Writes `replacementValue` when the Number cell matches `expectedValue`
   * after conversion to the cell's format.
   * @param typedArray The integer Number view to update.
   * @param index Cell to compare and possibly replace.
   * @param expectedValue Comparison value before conversion.
   * @param replacementValue Value to store on a match.
   * @returns The old cell value whether or not the comparison matched.
   * @example
   * const cell = new Int32Array(1)
   * Atomics.compareExchange(cell, 0, 0, 42) // returns 0 and writes 42
   */
  static compareExchange(typedArray: AtomicNumberArray, index: Number, expectedValue: Number, replacementValue: Number): Number

  /**
   * Writes the low 64 bits of `replacementValue` when the BigInt cell's bits
   * match the low 64 bits of `expectedValue`.
   * @param typedArray The BigInt view to update.
   * @param index Cell to compare and possibly replace.
   * @param expectedValue Comparison value before reduction modulo 2^64.
   * @param replacementValue Value to store on a match.
   * @returns The old signed or unsigned BigInt value even if comparison fails.
   */
  static compareExchange(typedArray: AtomicBigIntArray, index: Number, expectedValue: BigInt, replacementValue: BigInt): BigInt

  /**
   * Replaces a Number cell with a converted value.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Replacement converted to the cell format.
   * @returns The previous cell value.
   */
  static exchange(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Replaces a BigInt cell with the low 64 bits of a value.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Replacement reduced modulo 2^64.
   * @returns The previous cell value.
   */
  static exchange(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Queries whether atomic access of the given width can use lock-free operations.
   * @param size Width in bytes, truncated toward zero.
   * @returns `true` for 4. Sizes 1, 2 and 8 depend on the runtime. Other sizes return `false`.
   */
  static isLockFree(size: Number): Boolean

  /**
   * Reads a Number cell without modifying it.
   * @param typedArray The integer Number view to read.
   * @param index Cell position.
   * @returns The current cell value in its signed or unsigned interpretation.
   */
  static load(typedArray: AtomicNumberArray, index: Number): Number

  /**
   * Reads a BigInt cell without modifying it.
   * @param typedArray The BigInt view to read.
   * @param index Cell position.
   * @returns The current cell value in its signed or unsigned interpretation.
   */
  static load(typedArray: AtomicBigIntArray, index: Number): BigInt

  /**
   * Applies bitwise OR to a Number cell.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Operand converted to the cell format.
   * @returns The previous cell value.
   */
  static or(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Applies bitwise OR with the low 64 bits of a BigInt.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Operand whose low 64 bits are used.
   * @returns The previous cell value.
   */
  static or(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Stores the converted Number at `index`.
   * @param typedArray The integer Number view to update.
   * @param index Cell to write.
   * @param value Input, converted to an integer or infinity before storage.
   * @returns The integer-or-infinity value before conversion to the element width. For
   * example, storing 256 into a Uint8Array returns 256 and writes zero to the cell.
   */
  static store(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Stores the low 64 bits of a BigInt at `index`.
   * @param typedArray The BigInt view to update.
   * @param index Cell to write.
   * @param value Input BigInt.
   * @returns The original BigInt before reducing it modulo 2^64.
   */
  static store(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Subtracts from a Number cell and wraps the result to the cell width.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Subtrahend converted to the cell format.
   * @returns The previous cell value.
   */
  static sub(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Subtracts from a BigInt cell modulo 2^64.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Subtrahend reduced modulo 2^64.
   * @returns The previous cell value.
   */
  static sub(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt

  /**
   * Applies bitwise XOR to a Number cell.
   * @param typedArray The integer Number view to update.
   * @param index Cell position.
   * @param value Operand converted to the cell format.
   * @returns The previous cell value.
   */
  static xor(typedArray: AtomicNumberArray, index: Number, value: Number): Number

  /**
   * Applies bitwise XOR with the low 64 bits of a BigInt.
   * @param typedArray The BigInt view to update.
   * @param index Cell position.
   * @param value Operand whose low 64 bits are used.
   * @returns The previous cell value.
   */
  static xor(typedArray: AtomicBigIntArray, index: Number, value: BigInt): BigInt
}

/**
 * Binary data accepted by the text decoder. A buffer supplies all its bytes.
 * A view supplies only its own byte range. Encoding API arguments require
 * fixed-length backing storage.
 * @see https://webidl.spec.whatwg.org/#AllowSharedBufferSource
 */
export type AllowSharedBufferSource = Union<ArrayBufferLike, ArrayBufferView>

/**
 * Counts units consumed and bytes written by `TextEncoder.encodeInto`.
 */
export interface TextEncoderEncodeIntoResult {
  /**
   * Number of UTF-16 code units consumed, counting both units of a surrogate pair.
   */
  readonly read: Number

  /**
   * Number of UTF-8 bytes written to the destination view.
   */
  readonly written: Number
}

/**
 * Encodes strings as UTF-8. Unpaired UTF-16 surrogates are replaced with
 * U+FFFD before encoding.
 * @see https://encoding.spec.whatwg.org/#interface-textencoder
 */
export declare class TextEncoder {
  /**
   * Creates a UTF-8 encoder.
   */
  constructor()

  /**
   * The canonical output encoding name, always `"utf-8"`.
   */
  readonly encoding: "utf-8"

  /**
   * Encodes the entire string into new byte storage.
   * @param input String to encode. Defaults to the empty string.
   * @returns A fresh Uint8Array of exactly the encoded byte length, with no added BOM.
   */
  encode(input?: String): Uint8Array

  /**
   * Encodes as many complete Unicode scalar values as will fit, starting at
   * byte zero of `destination`. The rest of the destination stays unchanged.
   * @param source Text to encode.
   * @param destination Byte view to write into. Fixed-length shared storage is accepted.
   * @returns Counts of UTF-16 code units read and UTF-8 bytes written. A
   * detached view gives zero for both counts.
   * @trap The destination is backed by resizable or growable storage.
   * @example
   * const output = new Uint8Array(3)
   * const counts = new TextEncoder().encodeInto("A💡", output)
   * counts.read // 1
   * counts.written // 1
   */
  encodeInto(source: String, destination: Uint8Array): TextEncoderEncodeIntoResult
}

/**
 * Malformed input and byte-order mark handling for a TextDecoder.
 */
export declare class TextDecoderOptions {
  /**
   * Configures decoding of complete byte sequences.
   * @param fatal Whether malformed input causes a rejected decode. Defaults to `false`.
   * @param ignoreBOM Whether to preserve a leading BOM in Unicode output. Defaults to `false`.
   */
  constructor(fatal?: Boolean, ignoreBOM?: Boolean)

  /**
   * Whether to reject malformed sequences instead of substituting U+FFFD.
   */
  readonly fatal: Boolean

  /**
   * Whether to preserve an initial BOM when decoding UTF-8 or UTF-16.
   */
  readonly ignoreBOM: Boolean
}

/**
 * Decodes complete byte sequences with a selected WHATWG encoding. UTF-8 is
 * the default. Each call starts with a fresh decoder state.
 * @see https://encoding.spec.whatwg.org/#interface-textdecoder
 */
export declare class TextDecoder {
  /**
   * Selects an encoding and configures malformed input and BOM handling.
   * @param label An Encoding Standard label. ASCII case and surrounding ASCII
   * whitespace are ignored. Defaults to `"utf-8"`.
   * @param options Defaults to replacement mode with leading BOM removal.
   * @trap The label is unknown or selects the reserved `replacement` encoding.
   */
  constructor(label?: String, options?: TextDecoderOptions)

  /**
   * Canonical encoding name in lowercase, even if an alias was supplied.
   */
  readonly encoding: String

  /**
   * Whether malformed bytes reject the decode. Defaults to `false`.
   */
  readonly fatal: Boolean

  /**
   * Whether to preserve an initial UTF-8 or UTF-16 BOM. Defaults to `false`.
   */
  readonly ignoreBOM: Boolean

  /**
   * Decodes the input as a complete byte sequence. Replacement mode emits
   * U+FFFD for malformed sequences, including incomplete trailing sequences.
   * @param input A fixed-length buffer or a view over one. Omitted and
   * detached sources are treated as empty input.
   * @returns A promise for the decoded string. A leading U+FEFF in UTF-8 or
   * UTF-16 is removed unless `ignoreBOM` is true.
   * @rejects Error The input is malformed and `fatal` is true.
   * @trap The input has resizable or growable backing storage.
   * @example
   * const bytes = new TextEncoder().encode("Hello")
   * const text = await new TextDecoder().decode(bytes)
   */
  decode(input?: AllowSharedBufferSource): Promise<String, Error>
}

/**
 * HTML's Base64 helpers for strings whose code units represent individual bytes.
 * Use TextEncoder or TextDecoder to convert between Unicode text and UTF-8 bytes.
 * @see https://html.spec.whatwg.org/multipage/webappapis.html#base64-utility-methods
 * @see https://infra.spec.whatwg.org/#forgiving-base64
 */
export declare class Base64 {
  /**
   * Keeps the operations on the static side.
   */
  private constructor()

  /**
   * Decodes standard Base64. ASCII whitespace is ignored, and correctly formed
   * final groups with two or three symbols may omit padding.
   * @param data Base64 text using the standard alphabet.
   * @returns A promise for a string with one U+0000–U+00FF code unit per byte.
   * @rejects Error The input has invalid alphabet characters, length, or padding.
   */
  static atob(data: String): Promise<String, Error>

  /**
   * Encodes byte-valued code units as standard Base64.
   * @param data A string containing only code units in the range U+0000–U+00FF.
   * @returns Padded Base64 text without any line breaks.
   * @trap Any code unit is outside the byte range.
   * @example
   * Base64.btoa("Hi") // "SGk="
   */
  static btoa(data: String): String
}
