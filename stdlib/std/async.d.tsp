/**
 * Asynchronous standard library module (`std/async`).
 *
 * Provides Promise, cooperative cancellation through AbortSignal and
 * scheduling through Timer.
 */

import type { Error } from "std"
import type { Awaitable, Awaited, AwaitedError, Disposable, Optional } from "std/types"
import type { Array, Iterable, IteratorResult } from "std/collections"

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
   * @remarks Resolving a promise with itself triggers a Trap, preserving the
   * static rejection type `E` without adding a synthetic error case.
   * @example `new Promise<Int>((resolve, reject): void => { resolve(1) })`
   */
  constructor(executor: Promise.Executor<T, E>)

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
  static resolve<T>(value: T): Promise<Awaited<T>, AwaitedError<T>>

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
   * @param mode Omitted or `SettleMode.FailFast` to reject on the first failure.
   * @returns A promise for a new array of fulfillment values.
   * @rejects The reason of the first input rejection observed.
   * @remarks An empty input fulfills with an empty array.
   * @example `Promise.all([Promise.resolve(1), 2])` fulfills with `[1, 2]`.
   */
  static all<T, R = void>(
    values: Iterable<T, R>,
    mode?: SettleMode.FailFast
  ): Promise<Array<Awaited<T>>, AwaitedError<T>>

  /**
   * Consumes a synchronous iterable and waits for every input to settle.
   * Each fulfillment or rejection becomes an immutable tagged result.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @param mode `SettleMode.AllSettled` to collect every outcome.
   * @returns A promise for a new array of outcomes in iteration order.
   * Input rejections are captured as `Rejected` entries.
   * @remarks An empty input fulfills with an empty array.
   * @example A single rejected input yields an array containing one
   * `Promise.SettledResult.Rejected` entry.
   */
  static all<T, R = void>(
    values: Iterable<T, R>,
    mode: SettleMode.AllSettled
  ): Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>

  /**
   * Fulfills with the first observed fulfillment. Other inputs continue
   * independently. If every input rejects, the aggregate records reasons
   * in iteration order rather than in settlement order.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @returns A promise for the first successful value.
   * @rejects `Error` if every input rejects.
   * @remarks An empty input rejects with `Error`.
   * @example `Promise.any([Promise.reject(error), Promise.resolve(1)])`
   * fulfills with `1`.
   */
  static any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error>

  /**
   * Adopts the first input outcome observed, whether it is fulfillment
   * or rejection. Other inputs continue independently.
   * @typeParam T The element type before recursive promise adoption.
   * @typeParam R The iterator's completion type, `void` by default.
   * @param values Synchronous source of ordinary values and promises.
   * The iterator's completion payload is ignored.
   * @returns A promise with the first observed outcome.
   * @rejects The original error if a rejection wins the race.
   * @remarks An empty input remains pending.
   * @example
   * const first = Promise.race([Promise.reject(error), pendingRead])
   * // If the rejection is observed first, `first` rejects with `error`.
   * // The pending read continues.
   */
  static race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, AwaitedError<T>>

  /**
   * Creates a pending promise with externally accessible settlement functions.
   * Each call creates an independent promise and pair of functions.
   * @typeParam T The fulfillment value type. Defaults to `unknown` if uninferred.
   * @typeParam E The possible rejection reasons. Defaults to `never`.
   * @returns A record containing readonly `promise`, `resolve`, and `reject` fields.
   * @example
   * ```tsp
   * const pending = Promise.withResolvers<Int>()
   * pending.resolve(7)
   * const value = await pending.promise
   * ```
   */
  static withResolvers<T = unknown, E extends Error = never>(): Promise.WithResolvers<T, E>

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
    onFulfilled: Promise.Handler<T, U>,
    onRejected: Promise.Handler<E, V>
  ): Promise<Awaited<U | V>, AwaitedError<U | V>>

  /**
   * Transforms the fulfilled value and optionally handles an original
   * rejection. An omitted or `undefined` rejection handler forwards the
   * original error.
   * @typeParam U The fulfillment handler's result before promise adoption.
   * @typeParam V The optional rejection handler's result. Defaults to `never`.
   * @param onFulfilled Receives the fulfilled value asynchronously.
   * @param onRejected An optional recovery handler.
   * @returns A new promise that adopts the result of whichever handler runs.
   * @rejects An unhandled original rejection or a rejection from either handler.
   * @example `Promise.resolve(2).then(value => value + 1)` fulfills with `3`.
   */
  then<U, V = never>(
    onFulfilled: Promise.Handler<T, U>,
    onRejected?: Promise.Handler<E, V>
  ): Promise<Awaited<U | V>, E | AwaitedError<U | V>>

  /**
   * Registers handlers that may be omitted. An omitted or `undefined` handler
   * forwards the corresponding original outcome. `null` is not accepted.
   * @typeParam U The possible fulfillment handler's result. Defaults to `never`.
   * @typeParam V The possible rejection handler's result. Defaults to `never`.
   * @param onFulfilled Optional transformation of the fulfilled value.
   * @param onRejected Optional recovery from the original rejection.
   * @returns A new promise covering original and handler-produced outcomes.
   */
  then<U = never, V = never>(
    onFulfilled?: Promise.Handler<T, U>,
    onRejected?: Promise.Handler<E, V>
  ): Promise<T | Awaited<U | V>, E | AwaitedError<U | V>>

  /**
   * Recovers from an original rejection and forwards any original fulfillment.
   * @typeParam U The handler's result before recursive promise adoption.
   * @param onRejected Receives the original error asynchronously.
   * @returns A new promise with the original fulfillment or the recovery value.
   * @rejects A rejection from the handler's result.
   * @example `request().catch(reason => cachedValue)` uses `cachedValue`
   * only when `request()` rejects.
   */
  catch<U>(onRejected: Promise.Handler<E, U>): Promise<T | Awaited<U>, AwaitedError<U>>

  /**
   * Runs cleanup asynchronously when the original promise settles. A promise
   * returned by cleanup delays forwarding the original outcome until it
   * settles. Successful cleanup values are discarded.
   * @typeParam U The cleanup result. Defaults to `never` for an absent callback.
   * @param onFinally A zero-argument callback. Omit it or pass `undefined` to skip cleanup.
   * @returns A new promise with the original outcome after successful cleanup.
   * @rejects The cleanup rejection, if any, takes precedence over the
   * original outcome. Otherwise any original rejection passes through.
   * @example `request().finally(() => release())` waits if `release` returns
   * a promise.
   */
  finally<U = never>(onFinally?: Promise.FinallyHandler<U>): Promise<T, E | AwaitedError<U>>
}

/**
 * Helper types used by `Promise`, including settlement callbacks and the
 * tagged result of `Promise.all(..., SettleMode.AllSettled)`.
 */
export namespace Promise {
  /**
   * Commits a pending promise to a value or to following another promise.
   * @typeParam T The associated promise's fulfillment type.
   * @typeParam E The associated promise's rejection type. Defaults to `never`.
   */
  export interface Resolve<T, E extends Error = never> {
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
  export interface Reject<E extends Error> {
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
  export interface Executor<T, E extends Error = never> {
    /**
     * Starts the operation. The constructor does not wait for a callback result.
     * @param resolve Commits the promise to an immediate value or another promise.
     * @param reject Commits the promise to rejection with an `E`.
     * @returns `void`. Settle through `resolve` or `reject`.
     */
    (resolve: Resolve<T, E>, reject: Reject<E>): void
  }

  /**
   * One-argument reaction registered by `then` or `catch`.
   * @typeParam Value The original fulfillment value or rejection reason.
   * @typeParam Result The reaction's result before promise adoption.
   */
  export interface Handler<Value, Result> {
    /**
     * Processes the original outcome.
     * @param value The fulfillment value or rejection reason.
     * @returns The value or promise to adopt for the new promise.
     */
    (value: Value): Result
  }

  /**
   * Zero-argument cleanup callback registered by `finally`.
   * @typeParam Result The cleanup result before promise adoption.
   */
  export interface FinallyHandler<Result> {
    /**
     * Runs cleanup without receiving the original outcome.
     * @returns A value to discard or a promise to await before forwarding the outcome.
     */
    (): Result
  }

  /**
   * The promise and settlement functions created together by `withResolvers`.
   * Each function remains associated with the original promise when copied
   * out of the record.
   * @typeParam T The promise's fulfillment type.
   * @typeParam E The possible rejection reasons. Defaults to `never`.
   */
  export interface WithResolvers<T, E extends Error = never> {
    /**
     * The newly created pending promise that the two functions settle.
     */
    readonly promise: Promise<T, E>

    /**
     * The function for fulfilling the promise or adopting another promise.
     */
    readonly resolve: Resolve<T, E>

    /**
     * The function for rejecting the promise with an `E`.
     */
    readonly reject: Reject<E>
  }

  /**
   * Immutable tagged outcome collected by
   * `Promise.all(..., SettleMode.AllSettled)`. Reference payloads retain their
   * identities. Inspect the tag before using the corresponding value.
   * @typeParam T The fulfilled value type.
   * @typeParam E The rejection reason type. Defaults to `never`.
   */
  export enum SettledResult<T, E extends Error = never> {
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
    Rejected(reason: E)
  }
}

/**
 * Specifies how `Promise.all` handles input rejections.
 */
export enum SettleMode {
  /**
   * Reject as soon as the first input rejection is observed.
   */
  FailFast,

  /**
   * Wait for every input and collect each outcome as a `Promise.SettledResult`.
   */
  AllSettled
}

/**
 * Requests cooperative cancellation through a stable `AbortSignal`.
 * Consumers decide how to stop their work and how to report the outcome.
 * @example
 * ```tsp
 * using controller = new AbortController()
 * await request(controller.signal)
 * ```
 */
export class AbortController implements Disposable<void> {
  /**
   * Creates a controller whose signal is initially un-aborted and has no reason.
   */
  constructor()

  /**
   * The same signal for the lifetime of the controller. Share it with each
   * operation to cancel.
   */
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
 * through a controller or one of the static factories. Operations can check
 * `aborted` and return a typed rejected promise if cancellation is a
 * recoverable failure.
 */
export class AbortSignal {
  /**
   * Signals are created by their controller or by the static factories.
   */
  private constructor()

  /**
   * Starts as `false` and stays `true` after cancellation is requested.
   */
  readonly aborted: Boolean

  /**
   * Error supplied with the first cancellation request, if one was supplied.
   * `undefined` can also mean cancellation without a reason. Check `aborted`
   * to distinguish that case from a signal that is still active.
   */
  readonly reason: Optional<Error>

  /**
   * Registers a listener to run synchronously when cancellation is requested.
   * If the signal is already aborted, the listener runs immediately.
   * @param listener Receives the recorded reason, which may be `undefined`.
   * @returns A disposable registration that stops future notifications.
   */
  onAbort(listener: AbortSignal.Listener): Disposable<void>

  /**
   * Throws the recorded abort reason when cancellation has been requested.
   */
  throwIfAborted(): void

  /**
   * Returns a promise that fulfills when the signal is aborted.
   * @returns A promise carrying the recorded reason, or `undefined` when
   * cancellation has no reason.
   */
  waitAborted(): Promise<Optional<Error>, never>

  /**
   * Creates an already aborted signal without a controller.
   * @param reason An optional error to record as the abort reason.
   * @returns A signal whose `aborted` is `true`.
   */
  static abort(reason?: Error): AbortSignal

  /**
   * Creates a signal that aborts automatically after a delay.
   * @param milliseconds The delay in milliseconds. Negative values trigger a Trap.
   * @returns A signal that aborts once the delay elapses.
   */
  static timeout(milliseconds: Int): AbortSignal

  /**
   * Creates a signal that aborts when any supplied signal aborts.
   * @param signals The signals to observe.
   * @returns A combined signal that aborts with the first abort reason.
   */
  static any(signals: Iterable<AbortSignal>): AbortSignal
}

/**
 * Listener and helper types used by `AbortSignal`.
 */
export namespace AbortSignal {
  /**
   * Callback invoked when an observed signal becomes aborted.
   */
  export interface Listener {
    /**
     * Handles the cancellation request.
     * @param reason The recorded abort reason, or `undefined` if none was supplied.
     * @returns No value.
     */
    (reason: Optional<Error>): void
  }
}

/**
 * Cancellation-safe timer and asynchronous scheduling helpers. Timers are
 * disposable resources and can be released with `using`.
 */
export class Timer implements Disposable<void> {
  /**
   * Timers are created by the static scheduling methods.
   */
  private constructor()

  /**
   * Whether the timer will still fire or yield future ticks.
   */
  readonly active: Boolean

  /**
   * Cancels the timer. Calling it on an inactive timer has no effect.
   * @returns `void`.
   */
  dispose(): void

  /**
   * Restarts the timer from the current time.
   * @param milliseconds The replacement delay in milliseconds. Omit it to
   * reuse the current delay. Negative values trigger a Trap.
   * @returns `void`.
   */
  reset(milliseconds?: Int): void

  /**
   * Waits for a delay without needing a signal.
   * @param milliseconds The delay in milliseconds. Negative values trigger a Trap.
   * @returns A promise that fulfills after the delay.
   */
  static sleep(milliseconds: Int): Promise<void, never>

  /**
   * Waits for a delay unless the supplied signal aborts first.
   * @param milliseconds The delay in milliseconds. Negative values trigger a Trap.
   * @param signal The signal that cancels the wait and rejects with `Error`.
   * @returns A promise that fulfills after the delay or rejects on cancellation.
   */
  static sleep(milliseconds: Int, signal: AbortSignal): Promise<void, Error>

  /**
   * Schedules a callback to run once after a delay.
   * @param milliseconds The delay in milliseconds. Negative values trigger a Trap.
   * @param callback The action to run once. Its return value is discarded.
   * @returns A disposable timer that can be cancelled before it fires.
   * @example `using timer = Timer.timeout(100, () => refresh())`
   */
  static timeout(milliseconds: Int, callback: Timer.Callback): Timer

  /**
   * Schedules a callback to run once after a delay.
   */
  static delay(milliseconds: Int, callback: Timer.Callback): Timer

  /**
   * Alias for `Timer.timeout` that schedules a callback to run once.
   */
  static setTimeout(milliseconds: Int, callback: Timer.Callback): Timer

  /**
   * Cancels a scheduled timer. Cancelling an inactive timer has no effect.
   */
  static cancel(timer: Timer): void

  /**
   * Attaches a timeout limit to an asynchronous task.
   * @typeParam T The task's fulfillment value type.
   * @typeParam E The task's rejection type.
   * @param milliseconds The maximum duration in milliseconds. Negative values trigger a Trap.
   * @param task The promise to await within the limit.
   * @returns A promise adopting the task outcome, or rejecting with `Error`
   * if the timeout elapses first.
   */
  static timeout<T, E extends Error>(
    milliseconds: Int,
    task: Promise<T, E>
  ): Promise<T, E | Error>

  /**
   * Produces an asynchronous tick sequence without a cancellation signal.
   * @param milliseconds The interval in milliseconds. Negative values trigger a Trap.
   * @returns An async iterable yielding monotonically increasing tick counts.
   */
  static interval(
    milliseconds: Int
  ): Iterable<Int, void, Promise<IteratorResult<Int, void>, never>>

  /**
   * Produces an asynchronous tick sequence that stops when the signal aborts.
   * @param milliseconds The interval in milliseconds. Negative values trigger a Trap.
   * @param signal The signal that ends the sequence and rejects pending waits.
   * @returns An async iterable yielding monotonically increasing tick counts.
   */
  static interval(
    milliseconds: Int,
    signal: AbortSignal
  ): Iterable<Int, void, Promise<IteratorResult<Int, void>, Error>>
}

/**
 * Timer callback interfaces.
 */
export namespace Timer {
  /**
   * Callback invoked when a one-shot timer fires.
   */
  export interface Callback {
    /**
     * Runs the scheduled action.
     * @returns No value. Any returned value is discarded.
     */
    (): void
  }
}
