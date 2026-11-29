//! Collection standard library module (`std/collections`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only; runtime behavior is supplied by the compiler/runtime.

import type { Disposable, Hashable, IndexReadable, IndexWritable, Optional } from "std"
import type { Awaitable } from "std/async"

/** Mutable indexed sequence. Out-of-bounds direct indexing traps. */
export declare class Array<T> implements IndexReadable<Number, T>, IndexWritable<Number, T> {
  /** Returns the element at `index`. Negative indices count from the end; invalid indices return `undefined`. */
  at(index: Number): Optional<T>

  /** Number of elements in the array. */
  readonly length: Number

  /** Returns an iterator over the elements. */
  iterator(): Iterator<T>
}

/** Read-only view of an indexed sequence. */
export interface ReadonlyArray<T> extends IndexReadable<Number, T> {}

/** Hash-keyed mutable map. A missing key produces `undefined`. */
export declare class Map<K extends Hashable, V> {}

/** Read-only view of a hash-keyed map. */
export interface ReadonlyMap<K extends Hashable, V> {}

/** Hash-keyed mutable set. */
export declare class Set<T extends Hashable> {}

/** Read-only view of a hash-keyed set. */
export interface ReadonlySet<T extends Hashable> {}

/** Cursor that yields values and eventually returns a completion value. */
export interface Iterator<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  /** Advances the cursor and returns either a yield or a done result. */
  next(): Output
}

/** Value that can create an iterator. */
export interface Iterable<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> {
  /** Returns a new iterator over this value. */
  iterator(): Iterator<T, R, Output>
}

/** Iterator that is also iterable and disposable. */
export interface Generator<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>> extends Iterator<T, R, Output>, Iterable<T, R, Output>, Disposable<void> {
  /** Releases resources held by the generator. */
  dispose(): void
}

/** Result of advancing an iterator. */
export enum IteratorResult<T, R = void> {
  /** A yielded value of type `T`. */
  Yield(value: T),
  /** A completion value of type `R`. */
  Done(value: R),
}
