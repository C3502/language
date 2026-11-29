//! Asynchronous standard library module (`std/async`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only; runtime scheduling and cancellation are supplied by the
//! compiler/runtime.

import type { Disposable, Error, Optional, Union } from "std"
import type { Array } from "std/collections"

/** Result of an asynchronous computation that may reject with `E`. */
export declare class Promise<T, E extends Error = never> {
  /** Creates a promise that resolves to `value`, flattening awaited inputs. */
  static resolve<T = void, E extends Error = never>(value?: Awaitable<T, E>): Promise<T, E>

  /** Creates a promise rejected with `reason`. */
  static reject<T = never, E extends Error = never>(reason: E): Promise<T, E>

  /** Resolves when every input promise has fulfilled. */
  static all<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<T>, E>

  /** Resolves when every input promise has settled. */
  static allSettled<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<PromiseSettledResult<T, E>>, never>

  /** Resolves with the first fulfilled input, or rejects if all reject. */
  static any<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>

  /** Resolves or rejects with the first settled input. */
  static race<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>

  /** Registers fulfillment and rejection handlers. */
  then<U = T, F extends Error = never>(onFulfilled?: (value: T) => Awaitable<U, F>, onRejected?: (reason: E) => Awaitable<U, F>): Promise<U, Union<E, F>>

  /** Registers a rejection handler. */
  catch<U = T, F extends Error = never>(onRejected: (reason: E) => Awaitable<U, F>): Promise<U, F>

  /** Registers a handler invoked on settlement without changing the result value. */
  finally<F extends Error = never>(onFinally?: () => Awaitable<void, F>): Promise<T, Union<E, F>>
}

/** Transparent union of an immediate value and a promise producing it. */
export enum Awaitable<T, E extends Error = never> {
  T,
  Promise<T, E>,
}

/** Settled outcome of a promise. */
export enum PromiseSettledResult<T, E extends Error = never> {
  /** Successful outcome carrying `value`. */
  Fulfilled(value: T),
  /** Failed outcome carrying `reason`. */
  Rejected(reason: E),
}

/** Value type produced by awaiting `T`. */
export type Awaited<T> = T

/** Error type produced by awaiting `T`. */
export type AwaitedError<T> = T

/** Controller used to cancel cooperative asynchronous work. */
export declare class AbortController implements Disposable<void> {
  /** Creates a controller with a fresh signal. */
  constructor()

  /** Signal observed by cancellable operations. */
  readonly signal: AbortSignal

  /** Requests cancellation of the associated work. */
  abort(): void

  /** Requests cancellation and releases the controller. */
  dispose(): void
}

/** Signal that reports cooperative cancellation state. */
export declare class AbortSignal {
  /** Whether cancellation has been requested. */
  readonly aborted: Boolean

  /** Reason supplied with the cancellation, if any. */
  readonly reason: Optional<Error>
}

/** Schedules `callback` after `delay` milliseconds. */
export declare function setTimeout(...args): Number

/** Cancels a timeout previously scheduled by `setTimeout`. */
export declare function clearTimeout(...args): void

/** Schedules `callback` repeatedly with the given interval. */
export declare function setInterval(...args): Number

/** Cancels an interval previously scheduled by `setInterval`. */
export declare function clearInterval(...args): void
