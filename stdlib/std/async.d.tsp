//! Asynchronous standard library module (`std/async`).
//!
import type { AggregateError, Disposable, Error, Intersection, Nullable, Nullish, Optional, Union } from "std"
import { Transparent } from "std"
import type { Array, Iterable } from "std/collections"

/**
 * A nominal, reference-identity value representing an eventual outcome.
 * A promise starts pending and can fulfill or reject at most once. Reactions
 * run asynchronously, including reactions registered after settlement.
 * Awaiting a rejection transfers control to the nearest matching `catch`.
 * An unhandled rejection at an async function boundary rejects its result.
 *
 * Both type parameters are covariant. Recoverable failures flow through
 * the rejection type. A runtime Trap terminates the runtime instance and
 * bypasses promise reactions and rejection handlers.
 *
 * Exact event-loop ordering, unhandled-rejection reporting, and the outcome
 * of resolving a promise with itself are pending language design decisions.
 * @typeParam T The fulfillment value. `void` conveys completion without a payload.
 * @typeParam E The possible rejection reasons. Defaults to `never` when the
 * promise has no recoverable failure.
 * @see https://tc39.es/ecma262/2026/multipage/control-abstraction-objects.html#sec-promise-objects
 */
export class Promise<T, E extends Error = never> {
  /**
   * Allocates a pending promise and immediately invokes the executor once.
   * The first call to either settlement function commits the outcome, even
   * if the promise must wait for another promise to settle. If neither
   * function is ever called, the promise remains pending.
   * @param executor Receives the new promise's resolve and reject functions.
   * Its own return value is discarded. Report recoverable failure by calling
   * `reject`.
   * @example `new Promise<Number>((resolve, reject): void => { resolve(1) })`
   */
  constructor(executor: PromiseExecutor<T, E>)

  /**
   * Resolves the omitted input as `undefined`.
   * @returns An already fulfilled promise with no usable payload.
   */
  static resolve(): Promise<void>

  /**
   * Lifts a value into a promise or adopts the outcome of a genuine promise.
   * Returns the input itself if the same constructor created it.
   * Objects with a `then` member are ordinary values.
   * @typeParam T The input type before recursive promise adoption.
   * @param value An immediate value or a genuine promise.
   * @returns A promise with the ultimate fulfillment value and all possible
   * input rejection reasons.
   * @example `Promise.resolve(42)` fulfills with `42`.
   */
  static resolve<T>(value: T): Promise<Awaited<T>, Intersection<Error, AwaitedError<T>>>

  /**
   * Creates an already rejected promise carrying the supplied error.
   * @typeParam T An optional fulfillment type for use in a wider contract.
   * Defaults to `never` because this promise always rejects.
   * @typeParam E The rejection reason type. Defaults to `never` if uninferred.
   * @param reason The `Error` instance to expose to rejection handlers.
   * @returns A new rejected promise.
   */
  static reject<T = never, E extends Error = never>(reason: E): Promise<T, E>

  /**
   * Consumes a synchronous iterable and adopts each yielded value. The first
   * observed rejection rejects the result without cancelling other inputs.
   * Successful results are stored in iteration order, regardless of when
   * individual inputs settle. The iterator's completion payload is ignored.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * @returns A promise for a new array of fulfillment values.
   * @rejects The reason of the first input rejection observed.
   * @remarks ECMAScript fulfills an empty input with an empty array. TSP's
   * empty-input rule and tuple-position result typing are pending.
   * @example `Promise.all([Promise.resolve(1), 2])` fulfills with `[1, 2]`.
   */
  static all<T, R = void>(
    values: Iterable<T, R>,
  ): Promise<Array<Awaited<T>>, Intersection<Error, AwaitedError<T>>>

  /**
   * Collects the Unicode code points of a string in iteration order.
   * @param values The string to iterate.
   * @returns A promise for a new array with one string per code point.
   * The empty-string case follows the pending empty-input rule of `all`.
   */
  static all(values: String): Promise<Array<String>>

  /**
   * Consumes a synchronous iterable and waits for every input to settle.
   * Each fulfillment or rejection becomes an immutable tagged result.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @returns A promise for a new array of outcomes in iteration order.
   * Input rejections are captured as `Rejected` entries.
   * @remarks ECMAScript fulfills an empty input with an empty array. TSP's
   * empty-input rule and tuple-position result typing are pending.
   * @example A single rejected input yields an array containing one
   * `PromiseSettledResult.Rejected` entry.
   */
  static allSettled<T, R = void>(
    values: Iterable<T, R>,
  ): Promise<Array<PromiseSettledResult<Awaited<T>, Intersection<Error, AwaitedError<T>>>>, never>

  /**
   * Collects a fulfilled outcome for each Unicode code point of a string.
   * @param values The string to iterate.
   * @returns A promise for a new array of `Fulfilled` entries in iteration
   * order. The empty-string case follows the pending rule of `allSettled`.
   */
  static allSettled(values: String): Promise<Array<PromiseSettledResult<String>>, never>

  /**
   * Fulfills with the first observed fulfillment. Other inputs continue
   * independently. If every input rejects, the aggregate records reasons
   * in iteration order rather than in settlement order.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @returns A promise for the first successful value.
   * @rejects `AggregateError` if every input rejects.
   * @remarks ECMAScript rejects an empty input with an empty aggregate.
   * TSP's empty-input rule is pending, so the rejection type includes
   * `AggregateError` even when individual elements cannot reject.
   * @example `Promise.any([Promise.reject(error), Promise.resolve(1)])`
   * fulfills with `1`.
   */
  static any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, AggregateError>

  /**
   * Fulfills with the first Unicode code point of a nonempty string.
   * @param values The string to iterate.
   * @returns A promise for the first code point. The type allows the
   * `AggregateError` used by ECMAScript for an empty source while TSP's
   * empty-input rule is pending.
   */
  static any(values: String): Promise<String, AggregateError>

  /**
   * Adopts the first input outcome observed, whether it is fulfillment
   * or rejection. Other inputs continue independently.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @returns A promise with the first observed outcome.
   * @rejects The original error if a rejection wins the race.
   * @remarks ECMAScript leaves the result pending for an empty input.
   * TSP's empty-input rule is pending.
   * @example
   * const first = Promise.race([Promise.reject(error), pendingRead])
   * // If the rejection is observed first, `first` rejects with `error`.
   * // The pending read continues.
   */
  static race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Intersection<Error, AwaitedError<T>>>

  /**
   * Fulfills with the first Unicode code point of a nonempty string.
   * @param values The string to iterate.
   * @returns A promise for the first code point. The empty-string case
   * follows the pending empty-input rule of `race`.
   * @example `Promise.race("💡a")` fulfills with `"💡"`.
   */
  static race(values: String): Promise<String>

  /**
   * Immediately calls the callback with the supplied arguments and adopts
   * its result. A callback can report recoverable failure by returning a
   * rejected promise. A Trap still terminates the runtime instance.
   * @typeParam T The callback's result before recursive promise adoption.
   * @typeParam Args The ordered callback argument tuple. Defaults to `[]`.
   * @param callback A callable returning a value or a genuine promise.
   * @param args The arguments forwarded to the callback in order.
   * @returns A new promise for the callback's eventual outcome.
   * @example `Promise.try((value: Number) => value + 1, 2)` fulfills with `3`.
   */
  static try<T, Args = []>(
    callback: PromiseCallback<T, Args>,
    ...args: Args,
  ): Promise<Awaited<T>, Intersection<Error, AwaitedError<T>>>

  /**
   * Creates a pending promise with externally accessible settlement functions.
   * Each call creates an independent promise and pair of functions.
   * @typeParam T The fulfillment value type. Defaults to `unknown` if uninferred.
   * @typeParam E The possible rejection reasons. Defaults to `never`.
   * @returns A record containing `promise`, `resolve`, and `reject`.
   * @example
   * ```tsp
   * const pending = Promise.withResolvers<Number>()
   * pending.resolve(7)
   * const value = await pending.promise
   * ```
   */
  static withResolvers<T = unknown, E extends Error = never>(): PromiseWithResolvers<T, E>

  /**
   * Registers independent handlers for both outcomes. Only the handler
   * corresponding to the original outcome runs. To handle a rejection
   * produced by `onFulfilled`, attach a handler to the returned promise.
   * @typeParam U The fulfillment handler's result before promise adoption.
   * @typeParam V The rejection handler's result before promise adoption.
   * @param onFulfilled Receives the fulfilled value asynchronously.
   * @param onRejected Receives the original rejection reason asynchronously.
   * @returns A new promise that adopts the selected handler's result.
   * @rejects A rejection from either handler's result.
   */
  then<U, V>(
    onFulfilled: PromiseHandler<T, U>,
    onRejected: PromiseHandler<E, V>,
  ): Promise<Awaited<Union<U, V>>, Intersection<Error, AwaitedError<Union<U, V>>>>

  /**
   * Transforms the fulfilled value and optionally handles an original
   * rejection. An absent rejection handler forwards the original error.
   * @typeParam U The fulfillment handler's result before promise adoption.
   * @typeParam V The possible rejection handler's result. Defaults to `never`.
   * @param onFulfilled Receives the fulfilled value asynchronously.
   * @param onRejected An optional recovery handler.
   * @returns A new promise that adopts the result of whichever handler runs.
   * @rejects An unhandled original rejection or a rejection from either handler.
   * @example `Promise.resolve(2).then(value => value + 1)` fulfills with `3`.
   */
  then<U, V = never>(
    onFulfilled: PromiseHandler<T, U>,
    onRejected?: Nullable<PromiseHandler<E, V>>,
  ): Promise<Awaited<Union<U, V>>, Union<E, AwaitedError<Union<U, V>>>>

  /**
   * Handles every original rejection and optionally transforms fulfillment.
   * An absent fulfillment handler forwards the original value.
   * @typeParam U The possible fulfillment handler's result. Defaults to `never`.
   * @typeParam V The rejection handler's result. Defaults to `never` when uninferred.
   * @param onFulfilled An optional transformation, or `null` or `undefined`.
   * @param onRejected Receives the original rejection reason asynchronously.
   * @returns A new promise with a handler's result or the original fulfilled value.
   * @rejects A rejection from either handler's result.
   */
  then<U = never, V = never>(
    onFulfilled: Nullish<PromiseHandler<T, U>>,
    onRejected: PromiseHandler<E, V>,
  ): Promise<Union<T, Awaited<Union<U, V>>>, Intersection<Error, AwaitedError<Union<U, V>>>>

  /**
   * Registers handlers that may be absent at runtime. An outcome passes
   * through when its handler is `null`, `undefined`, or omitted.
   * @typeParam U The possible fulfillment handler's result. Defaults to `never`.
   * @typeParam V The possible rejection handler's result. Defaults to `never`.
   * @param onFulfilled Optional transformation of the fulfilled value.
   * @param onRejected Optional recovery from the original rejection.
   * @returns A new promise covering original and handler-produced outcomes.
   */
  then<U = never, V = never>(
    onFulfilled?: Nullable<PromiseHandler<T, U>>,
    onRejected?: Nullable<PromiseHandler<E, V>>,
  ): Promise<Union<T, Awaited<Union<U, V>>>, Union<E, AwaitedError<Union<U, V>>>>

  /**
   * Creates a new promise that forwards the original outcome.
   * @param onRejected An absent rejection handler.
   * @returns A separate promise with the original value or rejection reason.
   */
  catch(onRejected?: Nullable<never>): Promise<T, E>

  /**
   * Recovers from an original rejection and forwards any original fulfillment.
   * @typeParam U The handler's result before recursive promise adoption.
   * @param onRejected Receives the original error asynchronously.
   * @returns A new promise with the original fulfillment or the recovery value.
   * @rejects A rejection from the handler's result.
   * @example `request().catch(reason => cachedValue)` uses `cachedValue`
   * only when `request()` rejects.
   */
  catch<U>(onRejected: PromiseHandler<E, U>): Promise<Union<T, Awaited<U>>, Intersection<Error, AwaitedError<U>>>

  /**
   * Recovers from an original rejection when a handler is available.
   * @typeParam U The possible handler's result before recursive promise adoption.
   * @param onRejected A recovery handler or a nullish value to forward the error.
   * @returns A new promise covering the original and recovery fulfillment values.
   * @rejects The original error when no handler runs, or a rejection from recovery.
   */
  catch<U>(onRejected: Nullish<PromiseHandler<E, U>>): Promise<Union<T, Awaited<U>>, Union<E, AwaitedError<U>>>

  /**
   * Runs cleanup asynchronously when the original promise settles. A promise
   * returned by cleanup delays forwarding the original outcome until it
   * settles. Successful cleanup values are discarded.
   * @typeParam U The cleanup result. Defaults to `never` for an absent callback.
   * @param onFinally A zero-argument callback, or a nullish value to skip cleanup.
   * @returns A new promise with the original outcome after successful cleanup.
   * @rejects The cleanup rejection, if any, takes precedence over the
   * original outcome. Otherwise any original rejection passes through.
   * @example `request().finally(() => release())` waits if `release` returns
   * a promise.
   */
  finally<U = never>(onFinally?: Nullable<PromiseFinallyHandler<U>>): Promise<T, Union<E, AwaitedError<U>>>
}

/**
 * Reaction called after either promise outcome.
 * @typeParam Result The cleanup result before promise adoption.
 */
interface PromiseFinallyHandler<Result> {
  /**
   * Runs cleanup without receiving the original outcome.
   * @returns A value to discard or a promise to await before forwarding the outcome.
   */
  (): Result
}

/**
 * One-argument reaction registered by `then` or `catch`.
 * @typeParam Value The original fulfillment value or rejection reason.
 * @typeParam Result The reaction's result before promise adoption.
 */
interface PromiseHandler<Value, Result> {
  /**
   * Processes the original outcome.
   * @param value The fulfillment value or rejection reason.
   * @returns The value or promise to adopt for the new promise.
   */
  (value: Value): Result
}

/**
 * Callable that produces an ordinary value or a promise for use by a
 * promise operation. Its return type carries any asynchronous rejection.
 * @typeParam T The callback's complete return type before adoption.
 * @typeParam Args The ordered parameter tuple. Defaults to `[]`.
 * @remarks The language's constraint for generic rest parameter tuples is pending.
 */
export interface PromiseCallback<T, Args = []> {
  /**
   * Invokes the callback with the arguments supplied by the operation.
   * @param args The ordered callback arguments.
   * @returns The value or promise for the operation to adopt or discard.
   */
  (...args: Args): T
}

/**
 * Commits a pending promise to a value or to following another promise.
 * @typeParam T The associated promise's fulfillment type.
 * @typeParam E The associated promise's rejection type. Defaults to `never`.
 */
export interface PromiseResolve<T, E extends Error = never> {
  /**
   * Selects the outcome if neither settlement function has been called.
   * Adopting a pending promise commits the outcome before it settles.
   * @param value The fulfillment value or the promise to follow. Pass
   * `undefined` to fulfill a `Promise<void>` without a payload.
   * @returns `void`. Subsequent settlement calls have no effect.
   */
  (value: Awaitable<T, E>): void
}

/**
 * Commits a pending promise to rejection with an error.
 * @typeParam E The associated promise's rejection type.
 */
export interface PromiseReject<E extends Error> {
  /**
   * Selects rejection if neither settlement function has been called.
   * @param reason The error to retain as the rejection reason.
   * @returns `void`. A call after commitment has no effect.
   */
  (reason: E): void
}

/**
 * Synchronous setup callback for the `Promise` constructor. It can retain
 * the settlement functions and invoke them later.
 * @typeParam T The new promise's fulfillment type.
 * @typeParam E The new promise's rejection type. Defaults to `never`.
 */
export interface PromiseExecutor<T, E extends Error = never> {
  /**
   * Starts the operation. The constructor does not wait for a callback result.
   * @param resolve Commits the promise to an immediate value or another promise.
   * @param reject Commits the promise to rejection with an `E`.
   * @returns `void`. Settle through `resolve` or `reject`.
   */
  (resolve: PromiseResolve<T, E>, reject: PromiseReject<E>): void
}

/**
 * The promise and settlement functions created together by `withResolvers`.
 * Each function remains associated with the original promise when copied
 * out of the record.
 * @typeParam T The promise's fulfillment type.
 * @typeParam E The possible rejection reasons. Defaults to `never`.
 */
export interface PromiseWithResolvers<T, E extends Error = never> {
  /** The newly created pending promise that the two functions settle. */
  promise: Promise<T, E>

  /** The function for fulfilling the promise or adopting another promise. */
  resolve: PromiseResolve<T, E>

  /** The function for rejecting the promise with an `E`. */
  reject: PromiseReject<E>
}

/**
 * Transparent union for APIs that can produce a result immediately or later.
 * It introduces no wrapper or runtime tag. Awaiting either alternative
 * resumes asynchronously.
 * @typeParam T The eventual success value.
 * @typeParam E The possible rejection reasons. Defaults to `never`.
 */
@Transparent
export enum Awaitable<T, E extends Error = never> {
  /** Supplies an immediate value of type `T`. Awaiting it resumes asynchronously. */
  T,

  /** Awaiting this promise yields its fulfillment value or propagates its rejection of type `E`. */
  Promise<T, E>,
}

/**
 * Immutable tagged outcome from `Promise.allSettled`. Reference payloads
 * retain their identities. Inspect the tag before using the corresponding value.
 * @typeParam T The fulfilled value type.
 * @typeParam E The rejection reason type. Defaults to `never`.
 */
export enum PromiseSettledResult<T, E extends Error = never> {
  /**
   * Represents a fulfilled input.
   * @param value The eventual fulfillment value.
   * @returns An immutable outcome tagged `Fulfilled`.
   */
  Fulfilled(value: T),

  /**
   * Represents a rejected input.
   * @param reason The original error.
   * @returns An immutable outcome tagged `Rejected`.
   */
  Rejected(reason: E),
}

/**
 * Computes the success type of awaiting a value. Recursively unwraps genuine
 * promises and distributes across transparent unions. Plain values keep
 * their type. The result is `never` when there is no successful alternative.
 * @typeParam T The value or promise type to examine.
 * @returns The union of ultimate fulfillment types.
 * @example `Awaited<Union<Promise<Number>, String>>` is `Union<Number, String>`.
 */
export interface Awaited<T> {
  return match (T) {
    Promise<infer Value, infer Failure> => Awaited<Value>,
    _ => T,
  }
}

/**
 * Computes the recoverable rejection type of awaiting a value. Collects
 * errors at every genuine promise layer and distributes across transparent
 * unions. Plain values and runtime Traps contribute no rejection type.
 * @typeParam T The value or promise type to examine.
 * @returns The union of possible rejection reasons, or `never` if empty.
 * @example `AwaitedError<Promise<Promise<Number, SyntaxError>, RangeError>>`
 * is `Union<SyntaxError, RangeError>`.
 */
export interface AwaitedError<T> {
  return match (T) {
    Promise<infer Value, infer Failure> => Union<Failure, AwaitedError<Value>>,
    _ => never,
  }
}

/**
 * Requests cooperative cancellation through a stable `AbortSignal`.
 * Consumers decide how to stop their work and how to report the outcome.
 * Cancellation notification timing and integration with individual
 * operations are pending language design decisions.
 * @example
 * ```tsp
 * using controller = new AbortController()
 * await request(controller.signal)
 * ```
 */
export class AbortController implements Disposable<void> {
  /** Creates a controller whose signal is initially un-aborted and has no reason. */
  constructor()

  /** The same signal for the lifetime of the controller. Share it with each operation to cancel. */
  readonly signal: AbortSignal

  /**
   * Marks the signal as aborted. The first request wins, preserving its reason
   * on repeated calls.
   * @param reason An optional error to record on the signal. A request made
   * without a supplied reason may leave the reason absent.
   * @returns `void`. Operations observe the signal independently.
   */
  abort(reason?: Error): void

  /**
   * Requests cancellation as part of synchronous resource cleanup. Repeated
   * calls are harmless, and a reason already recorded by `abort` is preserved.
   * @returns `void`.
   */
  dispose(): void
}

/**
 * Read-only view of a cooperative cancellation request. Obtain a signal
 * from `AbortController.signal`. Operations can check `aborted` and return
 * a typed rejected promise if cancellation is a recoverable failure.
 */
export class AbortSignal {
  /** Signals are created by their controller. */
  private constructor()

  /** Starts as `false` and stays `true` after cancellation is requested. */
  readonly aborted: Boolean

  /**
   * Error supplied with the first cancellation request, if one was supplied.
   * `undefined` can also mean cancellation without a reason. Check `aborted`
   * to distinguish that case from a signal that is still active.
   */
  readonly reason: Optional<Error>
}

/**
 * Callable invoked by a timer. The scheduler discards its result, including
 * any returned promise, and continues independently.
 * @typeParam Args The ordered callback parameter tuple. Defaults to `[]`.
 * @remarks The language's constraint for generic rest parameter tuples is pending.
 */
export interface TimerCallback<Args = []> {
  /**
   * Runs the timer action with the arguments captured at registration.
   * @param args Arguments forwarded in their original order.
   * @returns An ignored result.
   */
  (...args: Args): unknown
}

/**
 * Schedules one future callback in the current runtime instance.
 * @typeParam Args The argument tuple forwarded to the callback. Defaults to `[]`.
 * @param callback The callable to run once.
 * @param delay Requested delay in milliseconds. Defaults to zero.
 * @param args Values to pass to the callback in order.
 * @returns The numeric handle for cancelling the pending timer.
 * @remarks Exact dispatch order, delay coercion, and clamping are pending.
 * A busy runtime can invoke the callback later than the requested delay.
 * @example `setTimeout((value: Number) => report(value), 100, 42)`.
 */
export function setTimeout<Args = []>(callback: TimerCallback<Args>, delay?: Number, ...args: Args): Number

/**
 * Cancels a pending timer in the current runtime instance. A callback
 * already running continues.
 * @param handle A handle from `setTimeout` or `setInterval`. Omitted,
 * expired, and unknown handles have no effect.
 * @returns `void`.
 */
export function clearTimeout(handle?: Number): void

/**
 * Schedules repeated invocations until the timer is cancelled. A tick
 * can start asynchronous work that continues after the callback returns.
 * @typeParam Args The argument tuple forwarded to every callback. Defaults to `[]`.
 * @param callback The callable to run on each tick.
 * @param delay Requested interval in milliseconds. Defaults to zero.
 * @param args Values to pass to the callback on each tick, in order.
 * @returns The numeric handle for cancelling future ticks.
 * @remarks Exact dispatch order, delay coercion, clamping, and missed-tick
 * behavior are pending. The requested interval is no timing guarantee.
 * @example `const handle = setInterval(() => refresh(), 1000)`.
 */
export function setInterval<Args = []>(callback: TimerCallback<Args>, delay?: Number, ...args: Args): Number

/**
 * Cancels future invocations for a timer in the current runtime instance.
 * Work already started by the callback continues independently.
 * @param handle A handle from `setInterval` or `setTimeout`. Omitted,
 * expired, and unknown handles have no effect.
 * @returns `void`.
 */
export function clearInterval(handle?: Number): void
