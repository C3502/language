//! Core standard library module (`std`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only: there are no function bodies, constructors with runtime
//! statements, enum values, or initialized constants. Implementations are
//! supplied by the compiler/runtime and are not part of this source file.
//!
//! `Number`, `String`, `Boolean`, `BigInt`, `Symbol`, and `Object` are also
//! Prelude members. They are available without an import, but an explicit
//! import aliases the same canonical declarations.

import { Transparent } from "std/ast"
import type { Awaitable } from "std/async"
import type { Iterable, Iterator } from "std/collections"

/** The primitive numeric type. Its runtime representation is implementation detail. */
export interface Number {
  /** Converts `value` to a primitive Number without creating a wrapper object. */
  (value?: unknown): Number
}

/** Members shared by the callable textual type declaration. */
interface StringMembers {
  /** Number of UTF-16 code units in the string. */
  readonly length: Number

  /** Iterates over UTF-16 code units. */
  codeUnits(): Iterable<Number>

  /** Iterates over Unicode code points. */
  codePoints(): Iterable<String>

  /** Iterates over user-perceived grapheme clusters. */
  graphemes(): Iterable<String>

  /** Returns the default iterator over Unicode code points. */
  iterator(): Iterator<String>
}

/** The immutable textual type. Indexing uses UTF-16 code units. */
export interface String extends StringMembers {
  /** Converts `value` to a primitive String without creating a wrapper object. */
  (value?: unknown): String
}

/** The primitive boolean type. */
export interface Boolean {
  /** Converts `value` to a primitive Boolean without creating a wrapper object. */
  (value?: unknown): Boolean
}

/** The primitive arbitrary-precision integer type. */
export interface BigInt {}

/** The primitive unique identity type. */
export interface Symbol {}

/** The common object type. `is` performs identity/SameValue comparison. */
export declare class Object {
  /** Whether `a` and `b` are the same value or object identity. */
  static is(a: unknown, b: unknown): Boolean
}

/** Base error class used by the explicit error channel. */
export declare class Error {}

/** Error reported for invalid evaluation. */
export declare class EvalError extends Error {}

/** Error reported when a value lies outside an accepted range. */
export declare class RangeError extends Error {}

/** Error reported when a referenced binding is invalid. */
export declare class ReferenceError extends Error {}

/** Error reported for invalid syntax. */
export declare class SyntaxError extends Error {}

/** Error reported for an invalid type. */
export declare class TypeError extends Error {}

/** Error reported for invalid URI handling. */
export declare class URIError extends Error {}

/** Error reported when a module cannot be loaded. */
export declare class ModuleLoadError extends Error {}

/**
 * Error produced when releasing a resource fails while another rejection is
 * already pending. `error` is the newest failure and `suppressed` is the
 * previous rejection.
 */
export declare class SuppressedError<E extends Error = Error, S extends Error = Error> extends Error {
  /** The newest resource-release failure. */
  readonly error: E

  /** The failure that was suppressed by the newest failure. */
  readonly suppressed: S

  /** Creates a suppressed error from the newest and the previous failure. */
  constructor(error: E, suppressed: S)
}

/** Error carrying several related failures. */
export declare class AggregateError extends Error {}

/** Regular-expression object. */
export declare class RegExp {}

/**
 * Weak reference to an object with reference identity. The referent may be
 * collected, in which case `deref` returns `undefined`.
 */
export declare class WeakRef<T extends Object> {
  /** Creates a weak reference to `target`. */
  constructor(target: T)

  /** Returns the referent if it is still reachable, otherwise `undefined`. */
  deref(): Optional<T>
}

/** Transparent union of `A` and `B`. */
export enum Union<A, B> {
  A,
  B,
}

/** Transparent intersection of `A` and `B`. */
@Transparent
export interface Intersection<A, B> extends A, B {}

/** Transparent union of `T` and `undefined`. */
export enum Optional<T> {
  T,
  Undefined,
}

/** Transparent union of `T` and `null`. */
export enum Nullable<T> {
  T,
  Null,
}

/** Transparent union of `T`, `null`, and `undefined`. */
export enum Nullish<T> {
  T,
  Null,
  Undefined,
}

/** Shape of a constructible value producing `T` from arguments `A`. */
export type Constructor<T, A extends unknown[] = unknown[]> = T

/** Instance type produced by a constructor type. */
export type InstanceType<T> = T

/** Argument tuple accepted by a constructor type. */
export type ConstructorParameters<T> = T

/** Resource whose `dispose` method may be synchronous or asynchronous. */
export interface Disposable<R extends Awaitable<void, Error> = Awaitable<void, Error>> {
  /** Releases the resource. */
  dispose(): R
}

/** Value that can create a copy using an implementation-defined strategy. */
export interface Cloneable<Output = this> {
  /** Returns a copy of this value. */
  clone(): Output
}

/** Value whose equality is compatible with its hash code. */
export interface Hashable extends Equatable {
  /** Returns the hash code consistent with equality. */
  hashCode(): Number
}

/** Addition protocol: `a + b`. */
export interface Addition<Operand = this, Output = this> {
  /** Returns the result of adding `operand`. */
  add(operand: Operand): Output
}

/** Subtraction protocol: `a - b`. */
export interface Subtraction<Operand = this, Output = this> {
  /** Returns the result of subtracting `operand`. */
  subtract(operand: Operand): Output
}

/** Multiplication protocol: `a * b`. */
export interface Multiplication<Operand = this, Output = this> {
  /** Returns the result of multiplying by `operand`. */
  multiply(operand: Operand): Output
}

/** Division protocol: `a / b`. */
export interface Division<Operand = this, Output = this> {
  /** Returns the result of dividing by `operand`. */
  divide(operand: Operand): Output
}

/** Remainder protocol: `a % b`. */
export interface Remainder<Operand = this, Output = this> {
  /** Returns the remainder after division by `operand`. */
  remainder(operand: Operand): Output
}

/** Exponentiation protocol. */
export interface Exponentiation<Operand = this, Output = this> {
  /** Returns this value raised to the power of `operand`. */
  exponentiate(operand: Operand): Output
}

/** Bitwise AND protocol. */
export interface BitwiseAnd<Operand = this, Output = this> {
  /** Returns the bitwise AND with `operand`. */
  bitwiseAnd(operand: Operand): Output
}

/** Bitwise OR protocol. */
export interface BitwiseOr<Operand = this, Output = this> {
  /** Returns the bitwise OR with `operand`. */
  bitwiseOr(operand: Operand): Output
}

/** Bitwise XOR protocol. */
export interface BitwiseXor<Operand = this, Output = this> {
  /** Returns the bitwise XOR with `operand`. */
  bitwiseXor(operand: Operand): Output
}

/** Left-shift protocol. */
export interface LeftShift<Operand = Number, Output = this> {
  /** Returns this value shifted left by `operand`. */
  leftShift(operand: Operand): Output
}

/** Right-shift protocol. */
export interface RightShift<Operand = Number, Output = this> {
  /** Returns this value shifted right by `operand`. */
  rightShift(operand: Operand): Output
}

/** Unsigned right-shift protocol. */
export interface UnsignedRightShift<Operand = Number, Output = this> {
  /** Returns this value shifted right by `operand` without sign extension. */
  unsignedRightShift(operand: Operand): Output
}

/** Unary plus protocol. */
export interface Positive<Output = this> {
  /** Returns the positive form of this value. */
  positive(): Output
}

/** Unary negation protocol. */
export interface Negation<Output = this> {
  /** Returns the negated value. */
  negate(): Output
}

/** Logical NOT protocol. */
export interface LogicalNot {
  /** Returns the logical negation as a Boolean. */
  not(): Boolean
}

/** Bitwise NOT protocol. */
export interface BitwiseNot<Output = this> {
  /** Returns the bitwise complement of this value. */
  bitwiseNot(): Output
}

/** Read protocol used by index access. */
export interface IndexReadable<Index, Output> {
  /** Returns the value stored at `index`. */
  get(index: Index): Output
}

/** Write protocol used by index assignment. */
export interface IndexWritable<Index, Value> {
  /** Stores `value` at `index`. */
  set(index: Index, value: Value): void
}

/** Value equality protocol. */
export interface Equatable<Operand = this> {
  /** Whether this value equals `operand`. */
  equals(operand: Operand): Boolean
}

/** Total ordering protocol. */
export interface Comparable<Operand = this> {
  /** Compares this value with `operand`. */
  compareTo(operand: Operand): Ordering
}

/** Declaration kinds that may carry a runtime annotation. */
export enum AnnotationTarget {
  ClassDeclaration,
  ClassMethodDeclaration,
  ClassMethodParameterDeclaration,
  ClassGetterDeclaration,
  ClassSetterDeclaration,
  ClassFieldDeclaration,
  InterfaceDeclaration,
  InterfaceMethodDeclaration,
  InterfaceMethodParameterDeclaration,
  InterfaceGetterDeclaration,
  InterfaceSetterDeclaration,
  InterfaceFieldDeclaration,
  EnumDeclaration,
  FunctionDeclaration,
  FunctionParameterDeclaration,
}

/** Whether an annotation is retained in source, binary metadata, or at runtime. */
export enum RetentionPolicy {
  Source = "source",
  Binary = "binary",
  Runtime = "runtime",
}

/** Phase in which an evaluation annotation is valid. */
export enum EvaluationTarget {
  CompileTime = "compile-time",
  Runtime = "runtime",
}

/** Platforms recognized by built-in conditional macros. */
export enum PlatformTarget {
  Windows = "windows",
  MacOS = "macos",
  Linux = "linux",
  Android = "android",
  IOS = "ios",
  HarmonyOS = "harmonyos",
  OpenHarmony = "openharmony",
  FreeBSD = "freebsd",
}

/** Architectures recognized by built-in conditional macros. */
export enum ArchitectureTarget {
  X64 = "x64",
  ARM64 = "arm64",
  X86 = "x86",
  ARM = "arm",
  RISCV64 = "riscv64",
  WASM32 = "wasm32",
  WASM64 = "wasm64",
}

/** Result of a total-order comparison. */
export enum Ordering {
  Less = 0,
  Equal = 1,
  Greater = 2,
  Unordered = 3,
}
