/**
 * Core standard library module (`std`).
 *
 * This file is an ambient declaration surface. Every exported entity is a
 * signature only: there are no function bodies, constructors with runtime
 * statements or initialized variables. Implementations are supplied by the
 * compiler/runtime and are not part of this source file.
 *
 * `Int`, `Float`, `String`, `Boolean`, `Object`, and `RegExp` are Prelude
 * members. They are available without an import, but an explicit import
 * aliases the same canonical declarations.
 */

import type { Node, TypeNode } from "std/ast"
import type {
  Addition,
  BitwiseAnd,
  BitwiseNot,
  BitwiseOr,
  BitwiseXor,
  Comparable,
  Division,
  Equatable,
  Exponentiation,
  IndexReadable,
  IndexWritable,
  LeftShift,
  LogicalNot,
  Multiplication,
  Negation,
  Ordering,
  Positive,
  Remainder,
  RightShift,
  Subtraction,
  UnsignedRightShift
} from "std/operator"
import type { Hashable, Optional } from "std/types"
import type { Array, Iterable, Iterator, ReadonlyArray } from "std/collections"

/**
 * Primitive 64-bit signed integer (`i64`). Arithmetic overflow, division by
 * zero, and `MIN_VALUE / -1` trigger a Trap. Construction and functional
 * conversion are intentionally unavailable; integer values remain primitive.
 * Fixed-width integer types live in `namespace Int`.
 */
export class Int implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
  /**
   * Blocks construction with `new`; integer values remain primitive.
   */
  private constructor()

  /**
   * Returns the minimum 64-bit signed integer value.
   * @returns The minimum `Int` value, `-9223372036854775808`.
   */
  static getMinValue(): Int

  /**
   * Returns the maximum 64-bit signed integer value.
   * @returns The maximum `Int` value, `9223372036854775807`.
   */
  static getMaxValue(): Int

  /**
   * Parses integer text into an `Int`. Leading whitespace and an optional
   * sign are accepted, and parsing stops at the first invalid digit.
   * @param text Integer text to parse.
   * @param radix Base from `2` through `36`. Defaults to `10`.
   * @returns The parsed integer value.
   * @throws `Error` When the text is invalid or the value is outside the `Int` range.
   * @trap If a supplied radix is outside `2` through `36`.
   * @example `Int.parse("101", 2)` returns `5`.
   */
  @Throws(Error)
  static parse(text: String, radix?: Int): Int

  /**
   * Formats the integer in the selected positional base with lowercase digits.
   * @param radix Base from `2` through `36`. Defaults to `10`.
   * @returns The formatted signed integer text.
   * @trap If `radix` is outside `2` through `36`.
   * @example `(255).toString(16)` produces `"ff"`.
   */
  toString(radix?: Int): String

  /**
   * Converts this integer to an IEEE 754 binary64 floating-point value.
   * Values beyond the exactly representable range round to the nearest `Float`.
   * @returns The nearest `Float` representation.
   */
  toFloat(): Float

  /**
   * Converts this value to a signed 8-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.Int8` range.
   */
  toInt8(): Int.Int8

  /**
   * Converts this value to a signed 16-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.Int16` range.
   */
  toInt16(): Int.Int16

  /**
   * Converts this value to a signed 32-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.Int32` range.
   */
  toInt32(): Int.Int32

  /**
   * Converts this value to an unsigned 8-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.UInt8` range.
   */
  toUInt8(): Int.UInt8

  /**
   * Converts this value to an unsigned 16-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.UInt16` range.
   */
  toUInt16(): Int.UInt16

  /**
   * Converts this value to an unsigned 32-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.UInt32` range.
   */
  toUInt32(): Int.UInt32

  /**
   * Converts this value to an unsigned 64-bit integer.
   * @returns The converted value.
   * @trap If this value is outside the `Int.UInt64` range.
   */
  toUInt64(): Int.UInt64

  /**
   * Implements `a + b`.
   * @param operand The right operand.
   * @returns The sum.
   * @trap If the result overflows the signed 64-bit range.
   */
  add(operand: Int): Int

  /**
   * Implements `a - b`.
   * @param operand The right operand.
   * @returns The difference.
   * @trap If the result overflows the signed 64-bit range.
   */
  subtract(operand: Int): Int

  /**
   * Implements `a * b`.
   * @param operand The right operand.
   * @returns The product.
   * @trap If the result overflows the signed 64-bit range.
   */
  multiply(operand: Int): Int

  /**
   * Implements `a / b` with truncation toward zero.
   * @param operand The divisor.
   * @returns The quotient.
   * @trap If `operand` is zero or `MIN_VALUE / -1` overflows.
   */
  divide(operand: Int): Int

  /**
   * Implements `a % b`.
   * @param operand The divisor.
   * @returns The remainder with the sign of the dividend.
   * @trap If `operand` is zero.
   */
  remainder(operand: Int): Int

  /**
   * Implements `a ** b`.
   * @param operand The exponent.
   * @returns The power.
   * @trap If the exponent is negative or the result overflows the signed 64-bit range.
   */
  exponentiate(operand: Int): Int

  /**
   * Implements `a & b`.
   * @param operand The right operand.
   * @returns The bitwise-AND result.
   */
  bitwiseAnd(operand: Int): Int

  /**
   * Implements `a | b`.
   * @param operand The right operand.
   * @returns The bitwise-OR result.
   */
  bitwiseOr(operand: Int): Int

  /**
   * Implements `a ^ b`.
   * @param operand The right operand.
   * @returns The bitwise-XOR result.
   */
  bitwiseXor(operand: Int): Int

  /**
   * Implements `a << b`.
   * @param operand The shift distance.
   * @returns The left-shift result.
   */
  leftShift(operand: Int): Int

  /**
   * Implements `a >> b` with sign extension.
   * @param operand The shift distance.
   * @returns The right-shift result.
   */
  rightShift(operand: Int): Int

  /**
   * Implements `a >>> b`.
   * @param operand The shift distance.
   * @returns The unsigned right-shift result.
   */
  unsignedRightShift(operand: Int): Int

  /**
   * Implements unary `+a`.
   * @returns This value.
   */
  positive(): Int

  /**
   * Implements unary `-a`.
   * @returns The negated value.
   * @trap If the value is the minimum signed 64-bit integer.
   */
  negate(): Int

  /**
   * Implements `~a`.
   * @returns The bitwise complement.
   */
  bitwiseNot(): Int

  /**
   * Compares this value with `operand` for equality.
   * @param operand The value to compare.
   * @returns Whether both values are equal.
   */
  equals(operand: Int): Boolean

  /**
   * Orders this value relative to `operand`.
   * @param operand The value to compare.
   * @returns The ordering result.
   */
  compareTo(operand: Int): Ordering

  /**
   * Returns a hash code consistent with `equals`.
   * @returns The hash code.
   */
  hashCode(): Int
}

/**
 * Fixed-width integer types that share the `Int` value model and conversion
 * rules. Each nested class provides the same arithmetic, bitwise, comparison,
 * and conversion surface with a narrower or unsigned range.
 */
export namespace Int {
  /**
   * Fixed-width signed 8-bit integer in the range -128 through 127. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class Int8 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; Int8 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by Int8.
     * @returns The minimum signed 8-bit integer value.
     */
    static getMinValue(): Int8

    /**
     * Returns the maximum value representable by Int8.
     * @returns The maximum signed 8-bit integer value.
     */
    static getMaxValue(): Int8

    /**
     * Parses integer text into a Int8. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the Int8 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): Int8

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the Int8 range.
     */
    add(operand: Int8): Int8

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the Int8 range.
     */
    subtract(operand: Int8): Int8

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the Int8 range.
     */
    multiply(operand: Int8): Int8

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the Int8 range.
     */
    divide(operand: Int8): Int8

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: Int8): Int8

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows Int8.
     */
    exponentiate(operand: Int8): Int8

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: Int8): Int8

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: Int8): Int8

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: Int8): Int8

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): Int8

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): Int8

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): Int8

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): Int8

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the Int8 range.
     */
    negate(): Int8

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): Int8

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: Int8): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: Int8): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width signed 16-bit integer in the range -32768 through 32767. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class Int16 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; Int16 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by Int16.
     * @returns The minimum signed 16-bit integer value.
     */
    static getMinValue(): Int16

    /**
     * Returns the maximum value representable by Int16.
     * @returns The maximum signed 16-bit integer value.
     */
    static getMaxValue(): Int16

    /**
     * Parses integer text into a Int16. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the Int16 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): Int16

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the Int16 range.
     */
    add(operand: Int16): Int16

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the Int16 range.
     */
    subtract(operand: Int16): Int16

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the Int16 range.
     */
    multiply(operand: Int16): Int16

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the Int16 range.
     */
    divide(operand: Int16): Int16

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: Int16): Int16

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows Int16.
     */
    exponentiate(operand: Int16): Int16

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: Int16): Int16

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: Int16): Int16

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: Int16): Int16

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): Int16

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): Int16

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): Int16

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): Int16

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the Int16 range.
     */
    negate(): Int16

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): Int16

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: Int16): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: Int16): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width signed 32-bit integer in the range -2147483648 through 2147483647. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class Int32 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; Int32 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by Int32.
     * @returns The minimum signed 32-bit integer value.
     */
    static getMinValue(): Int32

    /**
     * Returns the maximum value representable by Int32.
     * @returns The maximum signed 32-bit integer value.
     */
    static getMaxValue(): Int32

    /**
     * Parses integer text into a Int32. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the Int32 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): Int32

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the Int32 range.
     */
    add(operand: Int32): Int32

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the Int32 range.
     */
    subtract(operand: Int32): Int32

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the Int32 range.
     */
    multiply(operand: Int32): Int32

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the Int32 range.
     */
    divide(operand: Int32): Int32

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: Int32): Int32

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows Int32.
     */
    exponentiate(operand: Int32): Int32

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: Int32): Int32

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: Int32): Int32

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: Int32): Int32

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): Int32

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): Int32

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): Int32

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): Int32

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the Int32 range.
     */
    negate(): Int32

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): Int32

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: Int32): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: Int32): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width unsigned 8-bit integer in the range 0 through 255. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class UInt8 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; UInt8 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by UInt8.
     * @returns The minimum unsigned 8-bit integer value.
     */
    static getMinValue(): UInt8

    /**
     * Returns the maximum value representable by UInt8.
     * @returns The maximum unsigned 8-bit integer value.
     */
    static getMaxValue(): UInt8

    /**
     * Parses integer text into a UInt8. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the UInt8 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): UInt8

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the UInt8 range.
     */
    add(operand: UInt8): UInt8

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the UInt8 range.
     */
    subtract(operand: UInt8): UInt8

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the UInt8 range.
     */
    multiply(operand: UInt8): UInt8

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the UInt8 range.
     */
    divide(operand: UInt8): UInt8

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: UInt8): UInt8

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows UInt8.
     */
    exponentiate(operand: UInt8): UInt8

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: UInt8): UInt8

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: UInt8): UInt8

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: UInt8): UInt8

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): UInt8

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): UInt8

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): UInt8

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): UInt8

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the UInt8 range.
     */
    negate(): UInt8

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): UInt8

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: UInt8): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: UInt8): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width unsigned 16-bit integer in the range 0 through 65535. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class UInt16 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; UInt16 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by UInt16.
     * @returns The minimum unsigned 16-bit integer value.
     */
    static getMinValue(): UInt16

    /**
     * Returns the maximum value representable by UInt16.
     * @returns The maximum unsigned 16-bit integer value.
     */
    static getMaxValue(): UInt16

    /**
     * Parses integer text into a UInt16. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the UInt16 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): UInt16

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the UInt16 range.
     */
    add(operand: UInt16): UInt16

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the UInt16 range.
     */
    subtract(operand: UInt16): UInt16

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the UInt16 range.
     */
    multiply(operand: UInt16): UInt16

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the UInt16 range.
     */
    divide(operand: UInt16): UInt16

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: UInt16): UInt16

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows UInt16.
     */
    exponentiate(operand: UInt16): UInt16

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: UInt16): UInt16

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: UInt16): UInt16

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: UInt16): UInt16

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): UInt16

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): UInt16

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): UInt16

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): UInt16

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the UInt16 range.
     */
    negate(): UInt16

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): UInt16

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: UInt16): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: UInt16): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width unsigned 32-bit integer in the range 0 through 4294967295. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class UInt32 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; UInt32 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by UInt32.
     * @returns The minimum unsigned 32-bit integer value.
     */
    static getMinValue(): UInt32

    /**
     * Returns the maximum value representable by UInt32.
     * @returns The maximum unsigned 32-bit integer value.
     */
    static getMaxValue(): UInt32

    /**
     * Parses integer text into a UInt32. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the UInt32 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): UInt32

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the UInt32 range.
     */
    add(operand: UInt32): UInt32

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the UInt32 range.
     */
    subtract(operand: UInt32): UInt32

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the UInt32 range.
     */
    multiply(operand: UInt32): UInt32

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the UInt32 range.
     */
    divide(operand: UInt32): UInt32

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: UInt32): UInt32

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows UInt32.
     */
    exponentiate(operand: UInt32): UInt32

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: UInt32): UInt32

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: UInt32): UInt32

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: UInt32): UInt32

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): UInt32

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): UInt32

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): UInt32

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): UInt32

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the UInt32 range.
     */
    negate(): UInt32

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): UInt32

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: UInt32): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: UInt32): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }

  /**
   * Fixed-width unsigned 64-bit integer in the range 0 through 18446744073709551615. Arithmetic, division,
   * and conversions that fall outside this range trigger a Trap.
   */
  export class UInt64 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, BitwiseAnd, BitwiseOr, BitwiseXor, LeftShift, RightShift, UnsignedRightShift, Positive, Negation, BitwiseNot, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; UInt64 values remain primitive.
     */
    private constructor()

    /**
     * Returns the minimum value representable by UInt64.
     * @returns The minimum unsigned 64-bit integer value.
     */
    static getMinValue(): UInt64

    /**
     * Returns the maximum value representable by UInt64.
     * @returns The maximum unsigned 64-bit integer value.
     */
    static getMaxValue(): UInt64

    /**
     * Parses integer text into a UInt64. Leading whitespace and an optional
     * sign are accepted, and parsing stops at the first invalid digit.
     * @param text Integer text to parse.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The parsed integer value.
     * @throws `Error` When the text is invalid, the radix is out of range, or
     * the value is outside the UInt64 range.
     * @trap If a supplied radix is outside `2` through `36`.
     */
    @Throws(Error)
    static parse(text: String, radix?: Int): UInt64

    /**
     * Formats the value as text in the selected base.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted integer text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to a full-width signed 64-bit integer.
     * @returns The equivalent `Int` value.
     */
    toInt(): Int

    /**
     * Converts this value to an IEEE 754 binary64 floating-point value.
     * @returns The nearest `Float` representation.
     */
    toFloat(): Float

    /**
     * Converts this value to a signed 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int8` range.
     */
    toInt8(): Int.Int8

    /**
     * Converts this value to a signed 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int16` range.
     */
    toInt16(): Int.Int16

    /**
     * Converts this value to a signed 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.Int32` range.
     */
    toInt32(): Int.Int32

    /**
     * Converts this value to an unsigned 8-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt8` range.
     */
    toUInt8(): Int.UInt8

    /**
     * Converts this value to an unsigned 16-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt16` range.
     */
    toUInt16(): Int.UInt16

    /**
     * Converts this value to an unsigned 32-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt32` range.
     */
    toUInt32(): Int.UInt32

    /**
     * Converts this value to an unsigned 64-bit integer.
     * @returns The converted value.
     * @trap If this value is outside the `Int.UInt64` range.
     */
    toUInt64(): Int.UInt64

    /**
     * Implements `a + b` with wrapping disabled.
     * @param operand The right operand.
     * @returns The sum.
     * @trap If the result is outside the UInt64 range.
     */
    add(operand: UInt64): UInt64

    /**
     * Implements `a - b`.
     * @param operand The right operand.
     * @returns The difference.
     * @trap If the result is outside the UInt64 range.
     */
    subtract(operand: UInt64): UInt64

    /**
     * Implements `a * b`.
     * @param operand The right operand.
     * @returns The product.
     * @trap If the result is outside the UInt64 range.
     */
    multiply(operand: UInt64): UInt64

    /**
     * Implements `a / b` with truncation toward zero.
     * @param operand The divisor.
     * @returns The quotient.
     * @trap If `operand` is zero or the result is outside the UInt64 range.
     */
    divide(operand: UInt64): UInt64

    /**
     * Implements `a % b`.
     * @param operand The divisor.
     * @returns The remainder with the sign of the dividend.
     * @trap If `operand` is zero.
     */
    remainder(operand: UInt64): UInt64

    /**
     * Implements `a ** b`.
     * @param operand The exponent.
     * @returns The power.
     * @trap If the exponent is negative or the result overflows UInt64.
     */
    exponentiate(operand: UInt64): UInt64

    /**
     * Implements `a & b`.
     * @param operand The right operand.
     * @returns The bitwise-AND result.
     */
    bitwiseAnd(operand: UInt64): UInt64

    /**
     * Implements `a | b`.
     * @param operand The right operand.
     * @returns The bitwise-OR result.
     */
    bitwiseOr(operand: UInt64): UInt64

    /**
     * Implements `a ^ b`.
     * @param operand The right operand.
     * @returns The bitwise-XOR result.
     */
    bitwiseXor(operand: UInt64): UInt64

    /**
     * Implements `a << b`.
     * @param operand The shift distance.
     * @returns The left-shift result.
     */
    leftShift(operand: Int): UInt64

    /**
     * Implements `a >> b` with sign extension.
     * @param operand The shift distance.
     * @returns The right-shift result.
     */
    rightShift(operand: Int): UInt64

    /**
     * Implements `a >>> b`.
     * @param operand The shift distance.
     * @returns The unsigned right-shift result.
     */
    unsignedRightShift(operand: Int): UInt64

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): UInt64

    /**
     * Implements unary `-a`.
     * @returns The negated value.
     * @trap If the value cannot be negated in the UInt64 range.
     */
    negate(): UInt64

    /**
     * Implements `~a`.
     * @returns The bitwise complement.
     */
    bitwiseNot(): UInt64

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal.
     */
    equals(operand: UInt64): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns The ordering result.
     */
    compareTo(operand: UInt64): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }
}

/**
 * Primitive IEEE 754 binary64 floating-point value, including signed zeros,
 * infinities, and `NaN`. Construction and functional conversion are
 * intentionally unavailable; floating-point values remain primitive.
 * Fixed-width floating-point types live in `namespace Float`.
 */
export class Float implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, Positive, Negation, Equatable, Comparable, Hashable {
  /**
   * Blocks construction with `new`; floating-point values remain primitive.
   */
  private constructor()

  /**
   * Returns the gap from `1` to the next representable binary64 value.
   * @returns Exactly `2 ** -52`.
   */
  static getEpsilon(): Float

  /**
   * Returns the smallest positive binary64 value, including subnormal values.
   * @returns Approximately `5e-324`.
   */
  static getMinValue(): Float

  /**
   * Returns the largest finite positive binary64 value.
   * @returns Approximately `1.7976931348623157e308`.
   */
  static getMaxValue(): Float

  /**
   * Returns the `NaN` value produced by invalid operations such as `0 / 0`.
   * Test it with `isNaN`.
   * @returns The canonical `NaN` value.
   */
  static getNaN(): Float

  /**
   * Returns positive infinity, above every finite value.
   * @returns Positive infinity.
   */
  static getPositiveInfinity(): Float

  /**
   * Returns negative infinity, below every finite value.
   * @returns Negative infinity.
   */
  static getNegativeInfinity(): Float

  /**
   * Parses floating-point text into a `Float`. Leading whitespace and an
   * optional sign are accepted, and parsing stops at the first invalid
   * character. `Infinity`, `-Infinity`, and `NaN` spellings are recognized.
   * @param text Floating-point text to parse.
   * @returns The parsed floating-point value.
   * @throws `Error` When no valid prefix exists.
   * @example `Float.parse(" -1.25e2ms")` returns `-125`.
   */
  @Throws(Error)
  static parse(text: String): Float

  /**
   * Tests whether this value is finite, including both signed zeros.
   * @returns `true` for every finite value; `false` for infinities and `NaN`.
   */
  isFinite(): Boolean

  /**
   * Tests whether this value is `NaN`.
   * @returns `true` only for `NaN`.
   */
  isNaN(): Boolean

  /**
   * Tests whether this value is finite and has no fractional part.
   * @returns `true` for finite integral values, including either zero.
   */
  isInteger(): Boolean

  /**
   * Formats this value with one leading digit and a signed `e` exponent.
   * @param fractionDigits Digits after the decimal point, truncated toward
   * zero. Omission uses the fewest digits that reproduce the value.
   * @returns The exponential string. Nonfinite values use their ordinary
   * `toString()` spellings.
   * @trap If this value is finite and the converted digit count is outside
   * `0` through `100`.
   * @example `(125.0).toExponential(1)` produces `"1.3e+2"`.
   */
  toExponential(fractionDigits?: Int): String

  /**
   * Formats decimal fixed-point text and pads with trailing zeros to the
   * requested width.
   * @param fractionDigits Digits after the decimal point, truncated toward
   * zero. Defaults to zero.
   * @returns Fixed-point text. Values with magnitude at least `1e21` and
   * nonfinite values use ordinary `toString()` formatting.
   * @trap If the converted digit count is outside `0` through `100`.
   * @example `(1.25).toFixed(1)` produces `"1.3"`.
   */
  toFixed(fractionDigits?: Int): String

  /**
   * Rounds to a specified number of significant digits.
   * @param precision Significant digits, truncated toward zero. Omission uses
   * ordinary `toString()` formatting.
   * @returns The formatted string. Nonfinite values use ordinary `toString()`.
   * @trap If a precision is supplied for a finite value and converts outside
   * `1` through `100`.
   * @example `(123.45).toPrecision(2)` produces `"1.2e+2"`.
   */
  toPrecision(precision?: Int): String

  /**
   * Formats the value in a positional base with lowercase letter digits.
   * @param radix Base from `2` through `36`. Defaults to `10`.
   * @returns Text that identifies the value. Nonfinite values give `"NaN"`,
   * `"Infinity"`, or `"-Infinity"`.
   * @trap If `radix` is outside `2` through `36`.
   */
  toString(radix?: Int): String

  /**
   * Converts this value to an `Int` by truncating toward zero.
   * @returns The truncated integer value.
   * @trap If this value is nonfinite or outside the `Int` range.
   */
  toInt(): Int

  /**
   * Converts this value to an IEEE 754 binary32 floating-point value.
   * @returns The nearest `Float.Float32` representation, rounding ties to even.
   */
  toFloat32(): Float.Float32

  /**
   * Implements `a + b`.
   * @param operand The right operand.
   * @returns The sum.
   */
  add(operand: Float): Float

  /**
   * Implements `a - b`.
   * @param operand The right operand.
   * @returns The difference.
   */
  subtract(operand: Float): Float

  /**
   * Implements `a * b`.
   * @param operand The right operand.
   * @returns The product.
   */
  multiply(operand: Float): Float

  /**
   * Implements `a / b`.
   * @param operand The divisor.
   * @returns The quotient, including infinities and `NaN` according to IEEE 754.
   */
  divide(operand: Float): Float

  /**
   * Implements `a % b`.
   * @param operand The divisor.
   * @returns The IEEE 754 remainder.
   */
  remainder(operand: Float): Float

  /**
   * Implements `a ** b`.
   * @param operand The exponent.
   * @returns The power.
   */
  exponentiate(operand: Float): Float

  /**
   * Implements unary `+a`.
   * @returns This value.
   */
  positive(): Float

  /**
   * Implements unary `-a`.
   * @returns The negated value, including signed zero.
   */
  negate(): Float

  /**
   * Compares this value with `operand` for equality. `NaN` is unequal to every
   * value, and `+0` equals `-0`.
   * @param operand The value to compare.
   * @returns Whether both values are equal under IEEE 754 semantics.
   */
  equals(operand: Float): Boolean

  /**
   * Orders this value relative to `operand`.
   * @param operand The value to compare.
   * @returns `Ordering.Unordered` when either operand is `NaN`.
   */
  compareTo(operand: Float): Ordering

  /**
   * Returns a hash code consistent with `equals`.
   * @returns The hash code.
   */
  hashCode(): Int
}

/**
 * Fixed-width floating-point types that share the `Float` value model.
 */
export namespace Float {
  /**
   * IEEE 754 binary32 floating-point value. Arithmetic rounds each result to
   * binary32 precision, and conversion traps are reported through the same
   * rules as `Float`.
   */
  export class Float32 implements Addition, Subtraction, Multiplication, Division, Remainder, Exponentiation, Positive, Negation, Equatable, Comparable, Hashable {
    /**
     * Blocks construction with `new`; Float32 values remain primitive.
     */
    private constructor()

    /**
     * Returns the gap from `1` to the next representable binary32 value.
     * @returns Approximately `1.1920929e-7`.
     */
    static getEpsilon(): Float32

    /**
     * Returns the smallest positive binary32 value, including subnormals.
     * @returns Approximately `1.4012985e-45`.
     */
    static getMinValue(): Float32

    /**
     * Returns the largest finite positive binary32 value.
     * @returns Approximately `3.4028235e38`.
     */
    static getMaxValue(): Float32

    /**
     * Returns the `NaN` value.
     * @returns The canonical `NaN` value.
     */
    static getNaN(): Float32

    /**
     * Returns positive infinity.
     * @returns Positive infinity.
     */
    static getPositiveInfinity(): Float32

    /**
     * Returns negative infinity.
     * @returns Negative infinity.
     */
    static getNegativeInfinity(): Float32

    /**
     * Parses floating-point text into a `Float32`.
     * @param text Floating-point text to parse.
     * @returns The parsed floating-point value.
     * @throws `Error` When no valid prefix exists.
     */
    @Throws(Error)
    static parse(text: String): Float32

    /**
     * Tests whether this value is finite, including both signed zeros.
     * @returns `true` for every finite value; `false` for infinities and `NaN`.
     */
    isFinite(): Boolean

    /**
     * Tests whether this value is `NaN`.
     * @returns `true` only for `NaN`.
     */
    isNaN(): Boolean

    /**
     * Tests whether this value is finite and has no fractional part.
     * @returns `true` for finite integral values, including either zero.
     */
    isInteger(): Boolean

    /**
     * Formats this value with one leading digit and a signed `e` exponent.
     * @param fractionDigits Digits after the decimal point, truncated toward
     * zero. Omission uses the fewest digits that reproduce the value.
     * @returns The exponential string.
     * @trap If this value is finite and the converted digit count is outside
     * `0` through `100`.
     */
    toExponential(fractionDigits?: Int): String

    /**
     * Formats decimal fixed-point text and pads with trailing zeros.
     * @param fractionDigits Digits after the decimal point, truncated toward
     * zero. Defaults to zero.
     * @returns Fixed-point text.
     * @trap If the converted digit count is outside `0` through `100`.
     */
    toFixed(fractionDigits?: Int): String

    /**
     * Rounds to a specified number of significant digits.
     * @param precision Significant digits, truncated toward zero. Omission
     * uses ordinary `toString()` formatting.
     * @returns The formatted string.
     * @trap If a precision is supplied for a finite value and converts outside
     * `1` through `100`.
     */
    toPrecision(precision?: Int): String

    /**
     * Formats the value in a positional base with lowercase letter digits.
     * @param radix Base from `2` through `36`. Defaults to `10`.
     * @returns The formatted text.
     * @trap If `radix` is outside `2` through `36`.
     */
    toString(radix?: Int): String

    /**
     * Converts this value to an `Int` by truncating toward zero.
     * @returns The truncated integer value.
     * @trap If this value is nonfinite or outside the `Int` range.
     */
    toInt(): Int

    /**
     * Converts this value to a binary64 `Float`.
     * @returns The exactly widened `Float` value.
     */
    toFloat(): Float

    /**
     * Implements `a + b` with binary32 rounding.
     * @param operand The right operand.
     * @returns The rounded sum.
     */
    add(operand: Float32): Float32

    /**
     * Implements `a - b` with binary32 rounding.
     * @param operand The right operand.
     * @returns The rounded difference.
     */
    subtract(operand: Float32): Float32

    /**
     * Implements `a * b` with binary32 rounding.
     * @param operand The right operand.
     * @returns The rounded product.
     */
    multiply(operand: Float32): Float32

    /**
     * Implements `a / b` with binary32 rounding.
     * @param operand The divisor.
     * @returns The rounded quotient.
     */
    divide(operand: Float32): Float32

    /**
     * Implements `a % b` with binary32 rounding.
     * @param operand The divisor.
     * @returns The rounded remainder.
     */
    remainder(operand: Float32): Float32

    /**
     * Implements `a ** b` with binary32 rounding.
     * @param operand The exponent.
     * @returns The rounded power.
     */
    exponentiate(operand: Float32): Float32

    /**
     * Implements unary `+a`.
     * @returns This value.
     */
    positive(): Float32

    /**
     * Implements unary `-a`.
     * @returns The negated value, including signed zero.
     */
    negate(): Float32

    /**
     * Compares this value with `operand` for equality.
     * @param operand The value to compare.
     * @returns Whether both values are equal under IEEE 754 semantics.
     */
    equals(operand: Float32): Boolean

    /**
     * Orders this value relative to `operand`.
     * @param operand The value to compare.
     * @returns `Ordering.Unordered` when either operand is `NaN`.
     */
    compareTo(operand: Float32): Ordering

    /**
     * Returns a hash code consistent with `equals`.
     * @returns The hash code.
     */
    hashCode(): Int
  }
}

/**
 * The primitive boolean type. Construction and functional conversion are
 * intentionally unavailable; boolean values remain primitive.
 */
export class Boolean implements LogicalNot, Equatable, Hashable {
  /**
   * Blocks construction with `new`; boolean values remain primitive.
   */
  private constructor()

  /**
   * Formats this primitive boolean value as text.
   * @returns `"true"` or `"false"`.
   * @example `true.toString()` produces `"true"`.
   */
  toString(): String

  /**
   * Implements logical negation `!a`.
   * @returns The opposite boolean value.
   */
  not(): Boolean

  /**
   * Compares this value with `operand` for equality.
   * @param operand The value to compare.
   * @returns Whether both values are equal.
   */
  equals(operand: Boolean): Boolean

  /**
   * Returns a hash code consistent with `equals`.
   * @returns The hash code.
   */
  hashCode(): Int
}

/**
 * The common object type. Base values carry reference identity; the type
 * currently exposes no static or instance methods. Method planning is deferred
 * to a future standard-library revision.
 */
export class Object {}

/**
 * Object describing a failure. Pass it to `Promise.reject` to report a
 * recoverable failure. Unrecoverable runtime faults terminate the runtime
 * instance through a Trap.
 */
export class Error {
  /**
   * Display name, initially the name of the built-in error class.
   */
  name: String

  /**
   * Human-readable description, initially empty when no message is given.
   */
  message: String

  /**
   * Underlying error supplied at construction, initially `undefined` when omitted.
   * Chained failures link earlier errors through this field.
   */
  cause?: Optional<Error>

  /**
   * Implementation-defined stack trace text, initially `undefined` when unavailable.
   */
  stack?: Optional<String>

  /**
   * Indexed rejection reasons for an AggregateError. Ordinary errors leave
   * this field undefined.
   */
  errors: Array<Error>

  /**
   * Creates an error value.
   * @param message Human-readable description. Omit for an empty string.
   * @param cause Underlying error, stored unchanged and chained through `cause`.
   * @example `new Error("Could not load settings", new Error("Invalid JSON"))`
   * preserves the original parsing failure as `cause`.
   */
  constructor(message?: String, cause?: Error)

  /**
   * Formats the current name and message. An empty component is omitted.
   * @returns The nonempty component, an empty string if both are empty,
   * or the name followed by `": "` and the message if both are nonempty.
   * @example `new Error("Invalid size").toString()` gives `"Error: Invalid size"`.
   */
  toString(): String
}

/**
 * A compiled ECMAScript regular expression. The source and flags remain
 * fixed after construction. Global and sticky expressions keep a mutable
 * UTF-16 code-unit cursor in `lastIndex`.
 */
export class RegExp {
  /**
   * Blocks direct construction; use `RegExp.parse` to compile a pattern.
   */
  private constructor()

  /**
   * Compiles a pattern into a regular expression.
   * @param pattern Source text for the expression.
   * @param flags A sequence of `d`, `g`, `i`, `m`, `s`, `u`, `v`, and `y`.
   * Defaults to no flags.
   * @returns The compiled regular expression.
   * @throws `Error` When the pattern or flags are invalid.
   * @example `RegExp.parse("\\d+", "g")` compiles a global match for digits.
   */
  @Throws(Error)
  static parse(pattern: String, flags?: String): RegExp

  /**
   * Produces pattern text that matches the input literally. Characters
   * requiring escaping include syntax characters, certain punctuators,
   * whitespace, and lone surrogates.
   * @param text Literal text to embed in a regular-expression pattern.
   * @returns The escaped pattern fragment.
   * @example `RegExp.parse("^" + RegExp.escape("a.b") + "$").test("a.b")` is `true`.
   */
  static escape(text: String): String

  /**
   * Whether `s` allows the dot atom to match line terminators.
   */
  readonly dotAll: Boolean

  /**
   * Enabled flags in `dgimsuvy` order, or `""` when none are enabled.
   */
  readonly flags: String

  /**
   * Whether `g` makes repeated matching use and update `lastIndex`.
   */
  readonly global: Boolean

  /**
   * Whether `d` adds code-unit ranges to each match result's `indices`.
   */
  readonly hasIndices: Boolean

  /**
   * Whether `i` enables case-insensitive matching under the chosen Unicode mode.
   */
  readonly ignoreCase: Boolean

  /**
   * Whether `m` allows `^` and `$` to match at line boundaries inside the input.
   */
  readonly multiline: Boolean

  /**
   * Pattern text, escaped as needed for a regular-expression literal. Empty patterns produce `(?:)`.
   */
  readonly source: String

  /**
   * Whether `y` requires a match at `lastIndex` without searching later positions.
   */
  readonly sticky: Boolean

  /**
   * Whether the `u` Unicode flag is set, enabling code-point matching and Unicode syntax.
   */
  readonly unicode: Boolean

  /**
   * Whether the `v` flag enables Unicode matching with extended character-set syntax.
   */
  readonly unicodeSets: Boolean

  /**
   * Cursor used by `exec` and `test` in `g` or `y` mode. Assign a code-unit
   * offset to start there. Success stores the exclusive end of the match;
   * failure resets the cursor to zero. Other expressions leave this property intact.
   */
  lastIndex: Int

  /**
   * Finds one match and builds its capture array. With `g` or `y`, starts at
   * the current `lastIndex` and updates it to the match end, or resets it to
   * zero on failure. Without those flags the search starts at zero.
   * @param text The complete input text.
   * @returns The match with its capture metadata, or `undefined` when there is no match.
   * @example `RegExp.parse("(a)?b", "d").exec("b")` has `"b"` at index zero
   * and `undefined` for capture one and its range.
   */
  exec(text: String): Optional<RegExp.Match>

  /**
   * Checks whether matching succeeds. It follows the same `lastIndex` rules
   * as `exec`, including for empty matches and failures.
   * @param text The complete input text.
   * @returns `true` when a match exists.
   */
  test(text: String): Boolean

  /**
   * Returns a literal-style representation containing `/`, `source`, `/`, and `flags`, in that order.
   */
  toString(): String
}

/**
 * Helper types and callbacks used by regular-expression matching.
 */
export namespace RegExp {
  /**
   * Half-open UTF-16 code-unit range in the original input. `start` is
   * inclusive and `end` is exclusive. The positions coincide for an empty match.
   */
  export type MatchRange = [start: Int, end: Int]

  /**
   * Readable table of the named groups in a regular-expression match.
   * `get(name)` yields `undefined` for an unknown name or a group that did
   * not participate. A matched empty group has a value.
   * @typeParam Capture `String` for matched text or `RegExp.MatchRange` for indices.
   */
  export interface Groups<Capture> extends IndexReadable<String, Optional<Capture>> {}

  /**
   * The ranges produced for a successful match of an expression with `d`.
   * Entry zero covers the entire match. Later entries follow capture-number
   * order. An unmatched capture has an `undefined` entry.
   */
  export interface MatchIndices
    extends ReadonlyArray<Optional<MatchRange>>, IndexWritable<Int, Optional<MatchRange>> {
    /**
     * The ranges keyed by group name, or `undefined` when there are no named groups.
     */
    groups: Optional<Groups<MatchRange>>
  }

  /**
   * Captures and metadata for one successful regular-expression match.
   * Initially entry zero holds the entire matched substring. Capture `n`
   * is at index `n` and is `undefined` if it did not participate. A group
   * that matches without consuming input contributes an empty string.
   */
  export interface Match
    extends ReadonlyArray<Optional<String>>, IndexWritable<Int, Optional<String>> {
    /**
     * Zero-based UTF-16 code-unit position where the entire match starts.
     */
    index: Int

    /**
     * The complete original input string.
     */
    input: String

    /**
     * Captured text keyed by group name, or `undefined` when there are no named groups.
     */
    groups: Optional<Groups<String>>

    /**
     * The matching code-unit ranges when `d` is set, otherwise `undefined`.
     */
    indices: Optional<MatchIndices>
  }

  /**
   * Computes replacement text for a regular-expression match.
   */
  export interface ReplacementCallback {
    /**
     * Runs synchronously for each selected match.
     * @param matched The entire matched substring.
     * @param argumentsAfterMatch Captures in group-number order, including
     * `undefined` for groups that did not participate, followed by the
     * starting UTF-16 code-unit index and the entire original string. The
     * final argument is the `groups` table when the pattern has named groups.
     * @returns Text to insert verbatim.
     */
    (matched: String, ...argumentsAfterMatch: (Optional<String> | Int | Groups<String>)[]): String
  }
}

/**
 * Immutable primitive UTF-16 text. A direct `text[index]` read returns one
 * code unit and traps unless the index is a nonnegative integer within the
 * string. Default iteration walks code points.
 *
 * Unless documented otherwise, methods truncate fractional positions toward
 * zero.
 *
 * Construction and functional conversion are intentionally unavailable;
 * string values remain primitive and methods operate directly on them.
 */
export class String implements Addition, Equatable, Comparable, Hashable, IndexReadable<Int, String>, Iterable<String> {
  /**
   * Blocks construction with `new`; string values remain primitive.
   */
  private constructor()

  /**
   * Count of UTF-16 code units. A supplementary code point contributes two units.
   */
  readonly length: Int

  /**
   * Starts default string iteration at the beginning.
   * @returns A fresh cursor yielding one string per code point, preserving lone surrogates.
   */
  iterator(): Iterator<String>

  /**
   * Reads one code unit using a relative index.
   * @param index The position from the start, or from the end when negative. Defaults to zero.
   * @returns A one-code-unit string or `undefined` when the position is outside the string.
   * @example `"abc".at(-1)` is `"c"` and `"abc".at(3)` is `undefined`.
   */
  at(index?: Int): Optional<String>

  /**
   * Reads one code unit as text.
   * @param index The position from the start. Defaults to zero.
   * @returns A one-code-unit string or `""` when the position is outside the string.
   */
  charAt(index?: Int): String

  /**
   * Reads the numeric value of one code unit.
   * @param index The position from the start. Defaults to zero.
   * @returns An integer in `0x0000` through `0xFFFF`, or `undefined` outside the string.
   */
  charCodeAt(index?: Int): Optional<Int>

  /**
   * Decodes the code point beginning at a code-unit position. A trailing
   * surrogate at that position, or an unpaired leading surrogate, is
   * returned as its code-unit value.
   * @param index The position from the start. Defaults to zero.
   * @returns A numeric code point or `undefined` outside the string.
   * @example `"😀".codePointAt(0)` is `0x1F600` and `"😀".codePointAt(1)` is `0xDE00`.
   */
  codePointAt(index?: Int): Optional<Int>

  /**
   * Appends strings in argument order.
   * @param strings Text to append. With no arguments the receiver's value is returned.
   * @returns The concatenated text.
   */
  concat(...strings: String[]): String

  /**
   * Checks for a suffix ending at a specified boundary.
   * @param searchString The literal text to compare. The empty string always matches.
   * @param endPosition The exclusive boundary, clamped to the string and defaulting to its length.
   * @returns Whether the case-sensitive suffix matches exactly.
   */
  endsWith(searchString: String, endPosition?: Int): Boolean

  /**
   * Checks for a case-sensitive literal substring.
   * @param searchString The text to find. The empty string always matches.
   * @param position The earliest starting position, defaulting to zero and clamped to the string.
   * @returns Whether the substring occurs at or after that position.
   */
  includes(searchString: String, position?: Int): Boolean

  /**
   * Finds the first occurrence of a case-sensitive literal substring.
   * @param searchString The text to find. The empty string matches at the clamped starting position.
   * @param position The earliest starting position, defaulting to zero and clamped to the string.
   * @returns The starting code-unit index or `-1` when absent.
   */
  indexOf(searchString: String, position?: Int): Int

  /**
   * Tests whether every surrogate is paired. The empty string is well formed.
   * @returns Whether the text is well-formed UTF-16.
   */
  isWellFormed(): Boolean

  /**
   * Finds the last occurrence of a case-sensitive literal substring.
   * @param searchString The text to find. The empty string matches at the clamped starting position.
   * @param position The latest permitted starting position. Omitted starts at the end.
   * Other positions are clamped to the string.
   * @returns The starting code-unit index or `-1` when absent.
   */
  lastIndexOf(searchString: String, position?: Int): Int

  /**
   * Matches against a regular expression. A global expression scans from
   * code-unit offset zero, returns the matched strings, and leaves its cursor
   * at zero. A sticky expression starts at its logical `lastIndex`, advances
   * it to the match end (or resets it to zero on failure), and returns the
   * full match with captures. A plain expression starts at zero and preserves
   * its cursor.
   * @param pattern The regular expression to apply.
   * @returns The global matched strings or one captured match, or `undefined`
   * when no match exists.
   */
  match(pattern: RegExp): Optional<Array<String> | RegExp.Match>

  /**
   * Walks all matches and captures lazily. A supplied RegExp is copied with
   * its current `lastIndex`, leaving the original expression's state intact.
   * After an empty match the cursor advances by a code point in `u` or `v`
   * mode and a code unit otherwise.
   * @param pattern A global RegExp.
   * @returns A single-pass synchronous cursor. An unmatched input yields no elements.
   * @trap If the supplied RegExp lacks `g`.
   * @example For `"aba"` and pattern `"a"`, the matches start at offsets `0` and `2`.
   */
  matchAll(pattern: RegExp): Iterator<RegExp.Match>

  /**
   * Transforms text into a Unicode normalization form.
   * @param form `NFC` for canonical composition (the default), `NFD` for
   * canonical decomposition, or `NFKC`/`NFKD` for the compatibility forms.
   * @returns The normalized text.
   * @example `"e\u0301".normalize("NFC")` produces `"\u00E9"`.
   */
  normalize(form?: "NFC" | "NFD" | "NFKC" | "NFKD"): String

  /**
   * Pads the end to a target length by repeating and truncating the filler
   * in code units. Truncation can split a surrogate pair.
   * @param targetLength Desired code-unit length, clamped to a nonnegative length.
   * @param padString The filler, defaulting to one space.
   * @returns The padded string, or the receiver's value if long enough or the filler is empty.
   * @trap If the resulting string exceeds the maximum supported length.
   */
  padEnd(targetLength: Int, padString?: String): String

  /**
   * Pads the start to a target length by repeating and truncating the filler
   * in code units. The receiver is preserved in full.
   * @param targetLength Desired code-unit length, clamped to a nonnegative length.
   * @param padString The filler, defaulting to one space.
   * @returns The padded string, or the receiver's value if long enough or the filler is empty.
   * @trap If the resulting string exceeds the maximum supported length.
   * @example `"7".padStart(4, "ab")` produces `"aba7"`.
   */
  padStart(targetLength: Int, padString?: String): String

  /**
   * Concatenates repeated copies of the receiver.
   * @param count The copy count, truncated toward zero.
   * @returns The repeated text, empty for a zero count or an empty receiver.
   * @trap If the count is negative or the result is too long.
   */
  repeat(count: Int): String

  /**
   * Replaces the first literal match or the matches selected by a RegExp.
   * A global RegExp scans from zero, advances after empty matches, and
   * finishes with `lastIndex` zero. A non-global one follows `RegExp.exec`.
   * @param searchValue A literal substring or a regular expression. An
   * empty literal matches at the start.
   * @param replacement A template. `$$` inserts a dollar sign, `$&` the
   * match, and the dollar-backtick and `$'` insert the preceding and
   * following text. `$1` through `$99` refer to existing numbered captures.
   * `$<name>` refers to a named capture when there are named groups.
   * Unmatched captures substitute an empty string.
   * @returns The substituted text, or the receiver's value if no match exists.
   * @example `"abc".replace("b", "[$&]")` produces `"a[b]c"`.
   */
  replace(searchValue: String | RegExp, replacement: String): String

  /**
   * Replaces the first literal occurrence with the result of a synchronous callback.
   * @param searchValue The literal substring. An empty string matches at the start.
   * @param replacer Receives the match, its code-unit offset, and the original
   * input. Its result is inserted verbatim.
   * @returns The substituted text. A missing occurrence leaves the text unchanged and skips the callback.
   */
  replace(searchValue: String, replacer: String.StringReplacementCallback): String

  /**
   * Replaces RegExp matches with callback results. Global expressions
   * collect matches from zero before invoking callbacks in match order.
   * Non-global expressions select one match under the rules of `RegExp.exec`.
   * @param searchValue The regular expression.
   * @param replacer Receives match text, captures, offset, input and any
   * named-capture table. Its result is inserted verbatim.
   * @returns The substituted text. A missing match leaves the text unchanged and skips the callback.
   */
  replace(searchValue: RegExp, replacer: RegExp.ReplacementCallback): String

  /**
   * Replaces all non-overlapping matches, using the same substitution tokens
   * as `replace`. An empty literal matches at each code-unit boundary,
   * including both ends. A global RegExp scans from zero and resets `lastIndex`.
   * @param searchValue A literal substring or a global regular expression.
   * @param replacement The substitution template for each match.
   * @returns The substituted text or the receiver's value when no match exists.
   * @trap If a RegExp is supplied without `g`.
   * @example `"ab".replaceAll("", "-")` produces `"-a-b-"`.
   */
  replaceAll(searchValue: String | RegExp, replacement: String): String

  /**
   * Replaces all non-overlapping literal occurrences with callback results.
   * @param searchValue The literal substring. An empty string matches at every code-unit boundary.
   * @param replacer Runs synchronously in match order. Each result is inserted verbatim.
   * @returns The substituted text or the receiver's value when no match exists.
   */
  replaceAll(searchValue: String, replacer: String.StringReplacementCallback): String

  /**
   * Replaces all matches of a global expression with callback results.
   * Matches are collected from zero and `lastIndex` is reset before any callback runs.
   * @param searchValue The global regular expression.
   * @param replacer Runs synchronously in match order. Each result is inserted verbatim.
   * @returns The substituted text or the receiver's value when no match exists.
   * @trap If `searchValue` lacks `g`.
   */
  replaceAll(searchValue: RegExp, replacer: RegExp.ReplacementCallback): String

  /**
   * Finds the starting index of a regular-expression match. Matching
   * starts at zero and preserves the supplied expression's `lastIndex`.
   * @param pattern A compiled RegExp.
   * @returns The first match's code-unit index or `-1` when there is no match.
   */
  search(pattern: RegExp): Int

  /**
   * Extracts a half-open range of code units. Negative bounds count back
   * from the end. The resolved bounds are clamped to the string.
   * @param start The starting position, defaulting to zero.
   * @param end The exclusive end, defaulting to the string's length.
   * @returns The selected text, empty if end is at or before start.
   * @example `"abc".slice(-2)` produces `"bc"`.
   */
  slice(start?: Int, end?: Int): String

  /**
   * Splits at literal separator occurrences and discards the separators.
   * @param separator The literal separator. Omission preserves the string
   * as one item. An empty separator returns individual code units and
   * produces an empty array for an empty receiver.
   * @param limit The maximum result length. Zero returns an empty array.
   * @returns A new array of the resulting segments in order.
   * @example `",a,".split(",")` produces `["", "a", ""]`.
   */
  split(separator?: String, limit?: Int): Array<String>

  /**
   * Splits at RegExp matches or literal separator occurrences. RegExp
   * captures are inserted in order after each accepted split, including
   * `undefined` for an unmatched group. Empty RegExp matches at the input
   * edges or at an already-used boundary do not split the text. The
   * original RegExp is left intact.
   * @param separator A regular expression or a literal separator. Omission returns the entire string as one item.
   * @param limit The maximum result length, including captures. Zero returns an empty array.
   * @returns A new array of segments and any captured values.
   * @example `"a1b".split(RegExp.parse("(\\d)"))` produces `["a", "1", "b"]`.
   */
  split(separator?: String | RegExp, limit?: Int): Array<Optional<String>>

  /**
   * Checks for a prefix at the given position.
   * @param searchString The literal text to compare. The empty string always matches.
   * @param position The starting position, defaulting to zero and clamped to the string.
   * @returns Whether the case-sensitive prefix matches exactly.
   */
  startsWith(searchString: String, position?: Int): Boolean

  /**
   * Extracts a half-open range using bounds clamped to the string. Bounds
   * are exchanged if the clamped start is greater than the clamped end.
   * @param start The starting position, defaulting to zero.
   * @param end The exclusive end, defaulting to the string's length.
   * @returns The selected code units, empty when the bounds coincide.
   * @example `"abc".substring(2, 1)` produces `"b"`.
   */
  substring(start?: Int, end?: Int): String

  /**
   * Applies Unicode default lowercase mapping independently of locale.
   * @returns The lowercased text. Contextual and multi-code-point mappings are possible.
   */
  toLowerCase(): String

  /**
   * Applies Unicode default uppercase mapping independently of locale.
   * @returns The uppercased text. Its length may differ from the input's.
   * @example `"ß".toUpperCase()` produces `"SS"`.
   */
  toUpperCase(): String

  /**
   * Repairs ill-formed UTF-16 by replacing each lone surrogate with `U+FFFD`.
   * @returns Well-formed text with the same number of code units.
   */
  toWellFormed(): String

  /**
   * Returns this primitive string value unchanged.
   * @returns This string.
   */
  toString(): String

  /**
   * Removes ECMAScript whitespace and line terminators from both edges.
   * @returns The inner text, or the empty string when every code unit is trimmed.
   */
  trim(): String

  /**
   * Removes trailing ECMAScript whitespace and line terminators.
   * @returns The remaining text with its leading whitespace preserved.
   */
  trimEnd(): String

  /**
   * Removes leading ECMAScript whitespace and line terminators.
   * @returns The remaining text with its trailing whitespace preserved.
   */
  trimStart(): String

  /**
   * Implements `a + b`.
   * @param operand The text to append.
   * @returns The concatenated text.
   */
  add(operand: String): String

  /**
   * Compares this text with `operand` for equality.
   * @param operand The text to compare.
   * @returns Whether both strings have the same code units.
   */
  equals(operand: String): Boolean

  /**
   * Compares this text with `operand` lexicographically by UTF-16 code units.
   * @param operand The text to compare.
   * @returns The ordering result.
   */
  compareTo(operand: String): Ordering

  /**
   * Returns a hash code consistent with `equals`.
   * @returns The hash code.
   */
  hashCode(): Int

  /**
   * Reads one code unit by index for the index-access protocol.
   * @param index The code-unit position from the start.
   * @returns A one-code-unit string.
   * @trap If `index` is outside the string.
   */
  get(index: Int): String

  /**
   * Builds a string from UTF-16 code units.
   * @param codeUnits The units in output order, reduced modulo `65536`.
   * @returns The combined units, possibly containing lone surrogates. With no arguments returns `""`.
   * @example `String.fromCharCode(0xD83D, 0xDE00)` produces `"😀"`.
   */
  static fromCharCode(...codeUnits: Int[]): String

  /**
   * Builds a string from Unicode code points. A supplementary code point
   * becomes a surrogate pair. A surrogate value is emitted as one code unit.
   * @param codePoints Integers from `0` through `0x10FFFF` in output order.
   * @returns The encoded text, empty when called without arguments.
   * @trap If any code point is outside that range.
   * @example `String.fromCodePoint(0x1F600)` produces `"😀"`.
   */
  static fromCodePoint(...codePoints: Int[]): String

  /**
   * Interleaves raw segments with converted substitutions, preserving the
   * actual code units in each segment, including backslashes.
   * @param template The raw segments in output order.
   * @param substitutions Values inserted between successive segments.
   * Missing values contribute empty strings and extra values are ignored.
   * @returns The joined text, or `""` when there are no raw segments.
   */
  static raw(template: String.RawTemplate, ...substitutions: unknown[]): String
}

/**
 * String-namespaced helper contracts that accompany the String class.
 */
export namespace String {
  /**
   * Supplies the literal segments that `String.raw` interleaves with substitutions.
   */
  export interface RawTemplate {
    /**
     * Segments in source order, with one more segment than substitution for a complete template.
     */
    readonly raw: ReadonlyArray<String> | Array.IndexedSource<String>
  }

  /**
   * Computes literal replacement text for a string search.
   */
  export interface StringReplacementCallback {
    /**
     * Runs synchronously for each selected occurrence.
     * @param matched The matched text.
     * @param offset The match's starting UTF-16 code-unit index.
     * @param input The entire original string.
     * @returns Text to insert verbatim.
     */
    (matched: String, offset: Int, input: String): String
  }
}

/**
 * Declaration kinds that may carry a runtime annotation.
 */
export enum AnnotationTarget {
  /**
   * Allows the annotation on a class declaration.
   */
  ClassDeclaration = 0,
  /**
   * Allows the annotation on a class method declaration.
   */
  ClassMethodDeclaration = 1,
  /**
   * Allows the annotation on a parameter of a class method.
   */
  ClassMethodParameterDeclaration = 2,
  /**
   * Allows the annotation on a class getter declaration.
   */
  ClassGetterDeclaration = 3,
  /**
   * Allows the annotation on a class setter declaration.
   */
  ClassSetterDeclaration = 4,
  /**
   * Allows the annotation on a class field declaration.
   */
  ClassFieldDeclaration = 5,
  /**
   * Allows the annotation on an interface declaration.
   */
  InterfaceDeclaration = 6,
  /**
   * Allows the annotation on an interface method declaration.
   */
  InterfaceMethodDeclaration = 7,
  /**
   * Allows the annotation on a parameter of an interface method.
   */
  InterfaceMethodParameterDeclaration = 8,
  /**
   * Allows the annotation on an interface getter declaration.
   */
  InterfaceGetterDeclaration = 9,
  /**
   * Allows the annotation on an interface setter declaration.
   */
  InterfaceSetterDeclaration = 10,
  /**
   * Allows the annotation on an interface field declaration.
   */
  InterfaceFieldDeclaration = 11,
  /**
   * Allows the annotation on an enum declaration.
   */
  EnumDeclaration = 12,
  /**
   * Allows the annotation on a function declaration.
   */
  FunctionDeclaration = 13,
  /**
   * Allows the annotation on a parameter of a function declaration.
   */
  FunctionParameterDeclaration = 14
}

/**
 * Whether an annotation is retained in source, binary metadata, or at runtime.
 */
export enum AnnotationRetention {
  /**
   * Retains the annotation only in source text.
   */
  Source = "source",
  /**
   * Retains the annotation in compiled binary metadata.
   */
  Binary = "binary",
  /**
   * Retains the annotation for runtime reflection.
   */
  Runtime = "runtime"
}

/**
 * Restricts the declarations that a user annotation can decorate. Applying
 * `Target` more than once combines the allowed targets across applications.
 * An annotation with no `Target` uses the ordinary annotation target rules.
 */
export annotation Target {
  /**
   * Specifies the first allowed target and any additional targets.
   * @param target First allowed declaration category.
   * @param additionalTargets Other categories to include in the same target set.
   */
  constructor(target: AnnotationTarget, ...additionalTargets: AnnotationTarget[])
}

/**
 * Selects the compiler stage through which a user annotation is retained.
 * An annotation without this setting uses `AnnotationRetention.Source`.
 */
export annotation Retention {
  /**
   * Selects one retention policy. Each annotation declaration accepts one
   * application of `Retention`.
   * @param policy Lifetime of the annotation metadata.
   */
  constructor(policy: AnnotationRetention)
}

/**
 * Allows multiple uses of a user annotation on the same declaration.
 * The compiler retains the order in which the annotation uses appear.
 */
export annotation Repeatable {}

/**
 * Propagates a user annotation from a class to its subclasses.
 * The propagation follows the class inheritance chain.
 */
export annotation Inherited {}

/**
 * Links a declaration in a `.d.tsp` declaration file to its backing `.tsp`
 * implementation module and optional target symbol name.
 *
 * This built-in annotation is only valid in `.d.tsp` declaration files and
 * must be explicitly imported from `"std"`.
 */
export annotation Implementation {
  /**
   * Binds the annotated declaration to an implementation in `path`.
   * @param path Relative path to the backing `.tsp` implementation module.
   * @param symbol Optional declaration name in the target module; defaults to the same name.
   */
  constructor(path: String, symbol?: String)
}

/**
 * Phase in which an evaluation annotation is valid.
 */
export enum EvaluationTarget {
  /**
   * Evaluates the annotated declaration or static import at compile time.
   */
  CompileTime,
  /**
   * Activates the annotated declaration or static import in the runtime target.
   */
  Runtime
}

/**
 * Platforms recognized by built-in conditional macros.
 */
export enum PlatformTarget {
  /**
   * The Microsoft Windows platform.
   */
  Windows,
  /**
   * The Apple macOS platform.
   */
  MacOS,
  /**
   * The Linux platform.
   */
  Linux,
  /**
   * The Android platform.
   */
  Android,
  /**
   * The Apple iOS platform.
   */
  IOS,
  /**
   * The HarmonyOS platform.
   */
  HarmonyOS,
  /**
   * The OpenHarmony platform.
   */
  OpenHarmony,
  /**
   * The FreeBSD platform.
   */
  FreeBSD
}

/**
 * Architectures recognized by built-in conditional macros.
 */
export enum ArchitectureTarget {
  /**
   * The 64-bit x86 (x86-64) architecture.
   */
  X64,
  /**
   * The 64-bit ARM (AArch64) architecture.
   */
  ARM64,
  /**
   * The 32-bit x86 architecture.
   */
  X86,
  /**
   * The 32-bit ARM architecture.
   */
  ARM,
  /**
   * The 64-bit RISC-V architecture.
   */
  RISCV64,
  /**
   * The 32-bit WebAssembly target.
   */
  WASM32,
  /**
   * The 64-bit WebAssembly target.
   */
  WASM64
}

/**
 * Selects a declaration or static import for specific evaluation phases.
 * Repeated annotations combine their phase sets. The compiler applies the
 * filter before ordinary macro expansion and type checking.
 * Phase, platform, and architecture restrictions must all match. For
 * implementations of the same signature, the compiler selects the unique
 * most specific matching implementation before resolving overloads.
 *
 * @typeParam T Syntax category of the annotated declaration or static import.
 * @param declaration Syntax node supplied by the compiler.
 * @param phases At least one phase in which the declaration or import is active.
 * @returns The annotated node when its phase matches the compilation target.
 * @example Mark a function with `@Evaluation(EvaluationTarget.CompileTime)`
 * to make it available only during compile-time evaluation.
 */
export macro Evaluation<T extends Node>(declaration: T, ...phases: EvaluationTarget[]): T

/**
 * Restricts a declaration or static import to the given target platforms.
 * Repeated annotations combine their platform sets. Cross-compilation uses
 * the output platform, and inactive imports do not enter the dependency graph.
 *
 * @typeParam T Syntax category of the annotated declaration or static import.
 * @param declaration Syntax node supplied by the compiler.
 * @param platforms At least one platform on which the node is active.
 * @returns The annotated node when its platform matches the compilation target.
 * @example Put `@Platform(PlatformTarget.Windows)` above
 * `import { openFile } from "./native/windows"` to include that import on Windows targets.
 */
export macro Platform<T extends Node>(declaration: T, ...platforms: PlatformTarget[]): T

/**
 * Restricts a declaration or static import to the given target architectures.
 * Repeated annotations combine their architecture sets. This restriction
 * intersects with any platform or evaluation restriction on the same node.
 *
 * @typeParam T Syntax category of the annotated declaration or static import.
 * @param declaration Syntax node supplied by the compiler.
 * @param architectures At least one architecture on which the node is active.
 * @returns The annotated node when its architecture matches the compilation target.
 * @example Combine `@Architecture(ArchitectureTarget.ARM64)` with
 * `@Platform(PlatformTarget.Linux)` to select a Linux implementation for ARM64.
 */
export macro Architecture<T extends Node>(declaration: T, ...architectures: ArchitectureTarget[]): T

/**
 * Declares the recoverable errors a synchronous declaration may throw.
 * On a function-signature `interface` declaration head the annotation applies
 * to every call signature of that interface. The compiler checks every `throw` statement and every call to an annotated
 * declaration: callers must catch the error with `try`/`catch`, propagate it
 * through a covering `@Throws` declaration, or let an `async` function or
 * async generator merge it into the `Promise` rejection type. A synchronous
 * declaration without `@Throws` never throws recoverable errors.
 *
 * @typeParam T Syntax category of the annotated declaration.
 * @param declaration Syntax node supplied by the compiler.
 * @param errorType First recoverable `Error` subtype the annotated declaration
 * may throw. Arguments are type references only; callback parameters are
 * annotated with `@Forward` at the parameter instead of named here.
 * @param moreErrorTypes Additional recoverable `Error` subtypes; all types
 * combine into a union. Arguments are type references only.
 * @returns The annotated node.
 * @example Mark a synchronous parser with `@Throws(ParseError)` so callers must
 * catch `ParseError` or declare a covering `@Throws(ParseError)`.
 */
export macro Throws<T extends Node>(declaration: T, errorType: TypeNode, ...moreErrorTypes: TypeNode[]): T

/**
 * Declares capability requirements for a constructor, function, method,
 * accessor, or function-signature `interface` declaration (the annotation may
 * also be placed on individual call signatures), or injects a capability into
 * an uninitialized local `const` binding or a readonly class field. It is not
 * valid on a `class` declaration or a non-callable `interface` itself. Capabilities are matched by the exact
 * `(Type, Tag?)`
 * key: type arguments select the capability type, and an optional compile-time
 * string tag distinguishes implementations of the same type. `@Inject` on a
 * binding requests the binding type, and `@Inject("tag")` requests the binding
 * type with that tag. On declarations each `@Inject(...)` lists either one or
 * more capability or `effect` type references or a single non-effect
 * capability type paired with a tag, and annotations may repeat. Arguments are
 * type references only; callback parameters are annotated with `@Forward` at
 * the parameter instead of named here.
 *
 * @typeParam T Syntax category of the annotated declaration or binding.
 * @param declaration Syntax node supplied by the compiler.
 * @param spec Capability type references and/or a compile-time string tag.
 * @returns The annotated node.
 * @example `@Inject(Logger)` declares that the function requires a `Logger`;
 * `@Inject readonly db: Database` injects the field from the exact capability key.
 */
export macro Inject<T extends Node>(declaration: T, ...spec: (TypeNode | String)[]): T

/**
 * Marks a callable parameter as non-escaping and forwards the callback
 * argument's unhandled `@Throws(...)` errors and unhandled `@Inject(...)`
 * capabilities (including algebraic `effect` requirements) to the call site.
 *
 * `@Forward` takes no arguments and is written directly before a callable
 * parameter of a function, method, constructor, interface method, or interface
 * call signature. The annotated parameter may only be called or forwarded to
 * another `@Forward` parameter; returning it, storing it, or capturing it in an
 * escaping closure reports `E4075`. In an `async` declaration, forwarded
 * synchronous errors merge into the returned `Promise` rejection type.
 *
 * In `.tsp` implementation files the annotation may be omitted: the compiler
 * infers non-escaping forwarding from the body and `.d.tsp` emission
 * synthesizes `@Forward` on the inferred parameters. Declaration files and
 * interfaces without bodies must spell out the annotation.
 *
 * This is orthogonal to declaration-head `@Throws(...)` / `@Inject(...)`
 * contracts, which describe escaping, fixed contracts rather than forwarding
 * a callback argument's effects.
 *
 * @typeParam T Syntax category of the annotated parameter.
 * @param parameter Parameter node supplied by the compiler.
 * @returns The annotated parameter.
 * @example `map<U>(@Forward mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<U>`
 * forwards `mapper`'s unhandled errors and capabilities to `map` callers.
 */
export macro Forward<T extends Node>(parameter: T): T

/**
 * Provides a capability instance to the current lexical scope. Without
 * arguments the binding type is provided; `@Provide("tag")` provides the
 * binding type with a tag; `@Provide(T1, T2, ...)` exports the same instance
 * under one or more explicit interface types without a tag; and
 * `@Provide(T, "tag")` exports an explicit interface type with a tag.
 * Capabilities are matched by the exact `(Type, Tag?)` key without implicit
 * subtype matching.
 *
 * @typeParam T Syntax category of the annotated declaration or binding.
 * @param declaration Syntax node supplied by the compiler.
 * @param spec Capability type references and/or a compile-time string tag.
 * @returns The annotated node.
 * @example `@Provide(Logger)` exports the instance as `Logger` within the
 * current lexical scope; nested blocks may shadow the same exact key.
 */
export macro Provide<T extends Node>(declaration: T, ...spec: (TypeNode | String)[]): T

/**
 * Compiler-managed one-shot handler context bound as the second parameter of
 * an effect catch clause (`catch (Eff.op(...), ctx)`).
 *
 * `CatchContext` is non-escaping and cannot be implemented by user classes.
 * `resume(value)` and `throw(error)` share a single one-shot continuation
 * budget per handler invocation.
 *
 * @typeParam ResumeValue Return type expected by the suspended effect operation.
 * @typeParam Result Value produced by resuming the enclosing `try` block
 * (`Promise<...>` when the `try` or any `catch` contains `await`).
 * @typeParam ThrowError Recoverable error type declared by `@Throws(...)` on
 * the effect operation (`never` when the operation does not declare `@Throws`).
 * @typeParam ResumeError Unhandled recoverable error type that resuming the
 * `try` block may throw.
 */
export interface CatchContext<
  ResumeValue,
  Result,
  ThrowError extends Error = never,
  ResumeError extends Error = never
> {
  /**
   * Resumes the suspended `try` body by returning `value` from the effect
   * operation call site.
   */
  @Throws(ResumeError)
  resume(value: ResumeValue): Result

  /**
   * Resumes the suspended `try` body by throwing `error` at the effect
   * operation call site. Only callable when the effect operation declares a
   * matching `@Throws(...)` error type.
   */
  @Throws(ResumeError)
  throw(error: ThrowError): Result
}
