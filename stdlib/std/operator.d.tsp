//! Operator protocol standard library module (`std/operator`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only; runtime behavior is supplied by the compiler/runtime.

/**
 * Addition protocol for `a + b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Addition<Operand = this, Output = this> {
  /**
   * Implements `a + b`.
   * @param operand The right operand.
   * @returns The addition result.
   */
  add(operand: Operand): Output
}

/**
 * Subtraction protocol for `a - b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Subtraction<Operand = this, Output = this> {
  /**
   * Implements `a - b`.
   * @param operand The right operand.
   * @returns The subtraction result.
   */
  subtract(operand: Operand): Output
}

/**
 * Multiplication protocol for `a * b`. The left operand supplies the receiver
 * and the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Multiplication<Operand = this, Output = this> {
  /**
   * Implements `a * b`.
   * @param operand The right operand.
   * @returns The multiplication result.
   */
  multiply(operand: Operand): Output
}

/**
 * Division protocol for `a / b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Division<Operand = this, Output = this> {
  /**
   * Implements `a / b`.
   * @param operand The divisor operand.
   * @returns The division result.
   */
  divide(operand: Operand): Output
}

/**
 * Remainder protocol for `a % b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Remainder<Operand = this, Output = this> {
  /**
   * Implements `a % b`.
   * @param operand The divisor operand.
   * @returns The remainder result.
   */
  remainder(operand: Operand): Output
}

/**
 * Exponentiation protocol for `a ** b`. The left operand supplies the receiver
 * and the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Exponentiation<Operand = this, Output = this> {
  /**
   * Implements `a ** b`.
   * @param operand The exponent operand.
   * @returns The exponentiation result.
   */
  exponentiate(operand: Operand): Output
}

/**
 * Bitwise AND protocol for `a & b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface BitwiseAnd<Operand = this, Output = this> {
  /**
   * Implements `a & b`.
   * @param operand The right operand.
   * @returns The bitwise-AND result.
   */
  bitwiseAnd(operand: Operand): Output
}

/**
 * Bitwise OR protocol for `a | b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface BitwiseOr<Operand = this, Output = this> {
  /**
   * Implements `a | b`.
   * @param operand The right operand.
   * @returns The bitwise-OR result.
   */
  bitwiseOr(operand: Operand): Output
}

/**
 * Bitwise XOR protocol for `a ^ b`. The left operand supplies the receiver and
 * the right operand is passed as `operand`.
 * @typeParam Operand The right operand type, normally the receiver type.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface BitwiseXor<Operand = this, Output = this> {
  /**
   * Implements `a ^ b`.
   * @param operand The right operand.
   * @returns The bitwise-XOR result.
   */
  bitwiseXor(operand: Operand): Output
}

/**
 * Left-shift protocol for `a << b`.
 * @typeParam Operand The shift-distance type. It defaults to `Number`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface LeftShift<Operand = Number, Output = this> {
  /**
   * Implements `a << b`.
   * @param operand The shift distance.
   * @returns The left-shift result.
   */
  leftShift(operand: Operand): Output
}

/**
 * Sign-propagating right-shift protocol for `a >> b`.
 * @typeParam Operand The shift-distance type. It defaults to `Number`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface RightShift<Operand = Number, Output = this> {
  /**
   * Implements `a >> b`.
   * @param operand The shift distance.
   * @returns The right-shift result with sign extension.
   */
  rightShift(operand: Operand): Output
}

/**
 * Unsigned right-shift protocol for `a >>> b`.
 * @typeParam Operand The shift-distance type. It defaults to `Number`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface UnsignedRightShift<Operand = Number, Output = this> {
  /**
   * Implements `a >>> b`.
   * @param operand The shift distance.
   * @returns The right-shift result without sign extension.
   */
  unsignedRightShift(operand: Operand): Output
}

/**
 * Unary plus protocol for `+a`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Positive<Output = this> {
  /**
   * Implements `+a`.
   * @returns The positive-form result.
   */
  positive(): Output
}

/**
 * Unary negation protocol for `-a`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface Negation<Output = this> {
  /**
   * Implements `-a`.
   * @returns The negated result.
   */
  negate(): Output
}

/**
 * Logical NOT protocol for `!a`.
 */
export interface LogicalNot {
  /**
   * Implements `!a`.
   * @returns The logical negation as a Boolean.
   */
  not(): Boolean
}

/**
 * Bitwise NOT protocol for `~a`.
 * @typeParam Output The result type, normally the receiver type.
 */
export interface BitwiseNot<Output = this> {
  /**
   * Implements `~a`.
   * @returns The bitwise-complement result.
   */
  bitwiseNot(): Output
}

/**
 * Read protocol used by direct index access.
 * @typeParam Index The index expression type.
 * @typeParam Output The value produced for an index.
 */
export interface IndexReadable<Index, Output> {
  /**
   * Reads the value at `index`.
   * @param index The index expression.
   * @returns The stored value.
   */
  get(index: Index): Output
}

/**
 * Write protocol used by index assignment.
 * @typeParam Index The index expression type.
 * @typeParam Value The value accepted for an index.
 */
export interface IndexWritable<Index, Value> {
  /**
   * Stores `value` at `index`.
   * @param index The index expression.
   * @param value The value to store.
   * @returns Nothing.
   */
  set(index: Index, value: Value): void
}

/**
 * Value equality protocol. Both `==` and `===` use `equals`. The `!=` and `!==`
 * operators return its Boolean negation. Reference values without this protocol use
 * identity equality.
 * @typeParam Operand The comparison operand type, normally the receiver type.
 */
export interface Equatable<Operand = this> {
  /**
   * Compares this value with `operand`.
   * @param operand The value to compare.
   * @returns Whether the values are equal under this protocol.
   */
  equals(operand: Operand): Boolean
}

/**
 * Relational comparison protocol. A comparison invokes `compareTo` once on
 * the left operand. `Ordering.Unordered` makes `<`, `<=`, `>`, and `>=` all
 * evaluate to `false`.
 * @typeParam Operand The right operand type. Defaults to `this`.
 * @example If `left.compareTo(right)` returns `Ordering.Unordered`,
 * `left <= right` evaluates to `false`.
 */
export interface Comparable<Operand = this> {
  /**
   * Compares this value with `operand`.
   * @param operand The value to compare.
   * @returns The ordering of this receiver relative to `operand`.
   */
  compareTo(operand: Operand): Ordering
}

/**
 * Result of a relational comparison, including unordered operands.
 */
export enum Ordering {
  /**
   * The left operand sorts before the right operand.
   */
  Less = 0,
  /**
   * The operands have equal rank.
   */
  Equal = 1,
  /**
   * The left operand sorts after the right operand.
   */
  Greater = 2,
  /**
   * The operands are not ordered relative to each other.
   */
  Unordered = 3,
}
