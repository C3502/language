/**
 * Shared utility types and core protocol interfaces (`std/types`).
 *
 * Type aliases and interfaces in this module are compile-time declarations:
 * they introduce no runtime entities and carry no wrapper semantics.
 */

import type { Error } from "std"
import type { Equatable } from "std/operator"
import type { Promise } from "std/async"

/**
 * Union of `T` and `undefined`.
 * @typeParam T The value type before adding `undefined`.
 */
export type Optional<T> = T | undefined

/**
 * Union of `T` and `null`.
 * @typeParam T The value type before adding `null`.
 */
export type Nullable<T> = T | null

/**
 * Union of `T`, `null`, and `undefined`.
 * @typeParam T The value type before adding `null` and `undefined`.
 */
export type Nullish<T> = T | null | undefined

/**
 * Removes `null` and `undefined` from `T`, distributing across unions.
 * @typeParam T The value type to narrow.
 * @example `NonNullable<Optional<String>>` is `String`.
 */
export type NonNullable<T> {
  return Exclude<T, null | undefined>
}

/**
 * Removes union members assignable to `U`.
 * @typeParam T The union type to filter.
 * @typeParam U The member type to exclude.
 * @example `Exclude<Int | String, String>` is `Int`.
 */
export type Exclude<T, U> {
  return match (T) {
    U => never,
    _ => T,
  }
}

/**
 * Keeps union members assignable to `U`.
 * @typeParam T The union type to filter.
 * @typeParam U The member type to retain.
 * @example `Extract<Int | String, String>` is `String`.
 */
export type Extract<T, U> {
  return match (T) {
    U => T,
    _ => never,
  }
}

/**
 * Function type accepting a parameter tuple `P` and returning `R`.
 * @typeParam P The parameter tuple type.
 * @typeParam R The return type.
 */
export interface Callable<P, R> {
  /**
   * Invokes the callable with the declared parameter tuple.
   * @param args Arguments matching `P`.
   * @returns A value of type `R`.
   */
  (...args: P): R
}

/**
 * Extracts the parameter tuple of a callable type.
 * @typeParam F The callable type to inspect.
 * @example `Parameters<Callable<[String, Int], Boolean>>` is `[String, Int]`.
 */
export type Parameters<F> {
  return match (F) {
    Callable<infer P, infer R> => P,
    _ => never,
  }
}

/**
 * Extracts the return type of a callable type.
 * @typeParam F The callable type to inspect.
 * @example `ReturnType<Callable<[String], Int>>` is `Int`.
 */
export type ReturnType<F> {
  return match (F) {
    Callable<infer P, infer R> => R,
    _ => never,
  }
}

/**
 * Shape of a constructible value producing `T` from arguments `P`.
 * @typeParam T The constructed instance type.
 * @typeParam P The constructor argument tuple, empty by default.
 */
export interface Constructor<T, P extends unknown[] = []> {
  /**
   * Constructs an instance of `T` with the supplied arguments.
   */
  new (...args: P): T
}

/**
 * Instance type produced by a constructor type.
 * @typeParam T The constructor type to inspect.
 * @remarks Overload extraction follows the compiler's constructor utility rules.
 */
export type InstanceType<T> = T

/**
 * Argument tuple accepted by a constructor type.
 * @typeParam T The constructor type to inspect.
 * @remarks Overload extraction follows the compiler's constructor utility rules.
 */
export type ConstructorParameters<T> = T

/**
 * Union for APIs that can produce a result immediately or later.
 * It introduces no wrapper or runtime tag. Awaiting either alternative
 * resumes asynchronously.
 * @typeParam T The eventual success value.
 * @typeParam E The possible rejection reasons. Defaults to `never`.
 */
export type Awaitable<T, E extends Error = never> = T | Promise<T, E>

/**
 * Computes the success type of awaiting a value. Recursively unwraps genuine
 * promises and distributes across unions. Plain values keep
 * their type. The result is `never` when there is no successful alternative.
 * @typeParam T The value or promise type to examine.
 * @returns The union of ultimate fulfillment types.
 * @example `Awaited<Promise<Int> | String>` is `Int | String`.
 */
export type Awaited<T> {
  return match (T) {
    Promise<infer Value, infer Failure> => Awaited<Value>,
    _ => T,
  }
}

/**
 * Computes the recoverable rejection type of awaiting a value. Collects
 * errors at every genuine promise layer and distributes across
 * unions. Plain values and runtime Traps contribute no rejection type.
 * @typeParam T The value or promise type to examine.
 * @returns The union of possible rejection reasons, or `never` if empty.
 * @example `AwaitedError<Promise<Promise<Int, ErrorA>, ErrorB>>`
 * is `ErrorA | ErrorB`.
 */
export type AwaitedError<T>: Error {
  return match (T) {
    Promise<infer Value, infer Failure> => Failure | AwaitedError<Value>,
    _ => never,
  }
}

/**
 * Resource with deterministic cleanup through `dispose`.
 *
 * `using` accepts only synchronous release results, while `await using`
 * accepts synchronous, asynchronous, or mixed release contracts. Scope exit
 * releases registered resources in reverse acquisition order, awaiting one
 * release at a time. Nullish resources are skipped.
 * @typeParam R The release result, `void`, `Promise<void, E>`, or a union of
 * both. Defaults to `Awaitable<void, Error>`.
 * @example Use `await using resource = openResource()` when the resource's
 * `dispose` returns a promise.
 */
export interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>> {
  /**
   * Releases the resource. Implementations must make this operation idempotent.
   * Repeated calls during a pending asynchronous release wait for that same
   * operation.
   *
   * @returns `void` for synchronous release or a promise that settles when
   * asynchronous release completes.
   * @rejects The asynchronous release can reject. During `await using` cleanup,
   * the remaining resources are still released.
   */
  dispose(): R
}

/**
 * Value that defines its own copy operation. The implementation chooses
 * whether the copy is shallow or deep and must document that observable
 * contract, including which nested references the copy shares.
 * @typeParam Output The returned copy type, `this` by default.
 */
export interface Cloneable<Output = this> {
  /**
   * Creates a copy according to the implementation's documented strategy.
   * @returns The copied value.
   */
  clone(): Output
}

/**
 * Value whose equality and hash code are coherent.
 *
 * Values that compare equal must produce equal hash codes. Equality and hash
 * state must remain stable while the value is stored in a hash-based
 * collection. Mutating either can make later lookup or removal unreliable.
 * Map and Set use `SameValueZero` for primitive keys, reference identity for
 * ordinary references, and this protocol for `Hashable` references. A
 * reference that implements only `Equatable` still uses identity as a key.
 * @example Keys that compare equal by ID must produce the same ID-based hash.
 * Keep the ID stable while the key is stored.
 */
export interface Hashable extends Equatable {
  /**
   * Returns a hash code consistent with `equals`.
   * @returns The integer hash code.
   */
  hashCode(): Int
}
