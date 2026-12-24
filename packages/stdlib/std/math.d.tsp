/**
 * Mathematical standard library module (`std/math`).
 *
 * Every member is exported at the top level; there is no `Math` namespace.
 * Names use complete English camelCase spellings. Constants are exposed as
 * zero-argument functions so that they share the module's function call
 * surface. Transcendental results are approximate, and each operation
 * documents how it treats `NaN`, signed zero, and infinities.
 */

import type { Iterable } from "std/collections"

/**
 * Returns Euler's number, the base of the natural logarithm.
 * @returns Approximately `2.718281828459045`.
 */
export function getEulerNumber(): Float

/**
 * Returns the ratio of a circle's circumference to its diameter.
 * @returns Approximately `3.141592653589793`.
 */
export function getPi(): Float

/**
 * Returns the natural logarithm of `2`.
 * @returns Approximately `0.6931471805599453`.
 */
export function getNaturalLogarithmOf2(): Float

/**
 * Returns the natural logarithm of `10`.
 * @returns Approximately `2.302585092994046`.
 */
export function getNaturalLogarithmOf10(): Float

/**
 * Returns the base-2 logarithm of Euler's number.
 * @returns Approximately `1.4426950408889634`.
 */
export function getLogarithm2OfE(): Float

/**
 * Returns the base-10 logarithm of Euler's number.
 * @returns Approximately `0.4342944819032518`.
 */
export function getLogarithm10OfE(): Float

/**
 * Returns the square root of `2`.
 * @returns Approximately `1.4142135623730951`.
 */
export function getSquareRootOf2(): Float

/**
 * Returns the square root of one half.
 * @returns Approximately `0.7071067811865476`.
 */
export function getSquareRootOfHalf(): Float

/**
 * Returns the absolute value of an `Int`.
 * @param value The integer whose magnitude to compute.
 * @returns The nonnegative magnitude.
 * @trap If `value` is `Int.getMinValue()`, whose magnitude is not representable.
 */
export function absolute(value: Int): Int

/**
 * Returns the absolute value of a `Float`.
 * @param value The number whose magnitude to compute.
 * @returns The magnitude, with `-0` becoming `+0` and either infinity becoming
 * positive infinity. `NaN` propagates.
 */
export function absolute(value: Float): Float

/**
 * Returns the sign of an `Int`.
 * @param value The integer whose sign to inspect.
 * @returns `-1` for negative values, `0` for zero, and `1` for positive values.
 */
export function sign(value: Int): Int

/**
 * Returns the sign of a `Float`.
 * @param value The number whose sign to inspect.
 * @returns `-1` for negative inputs and `1` for positive inputs. Signed zeros
 * and `NaN` pass through.
 */
export function sign(value: Float): Float

/**
 * Returns the least of one or more `Int` values.
 * @param first The first candidate. At least one argument is required.
 * @param rest Additional candidates.
 * @returns The least candidate.
 */
export function minimum(first: Int, ...rest: Int[]): Int

/**
 * Returns the least of zero or more `Float` values.
 * @param values Candidate values.
 * @returns The least candidate, preferring `-0` over `+0`. No values gives
 * positive infinity, and any `NaN` input gives `NaN`.
 */
export function minimum(...values: Float[]): Float

/**
 * Returns the greatest of one or more `Int` values.
 * @param first The first candidate. At least one argument is required.
 * @param rest Additional candidates.
 * @returns The greatest candidate.
 */
export function maximum(first: Int, ...rest: Int[]): Int

/**
 * Returns the greatest of zero or more `Float` values.
 * @param values Candidate values.
 * @returns The greatest candidate, preferring `+0` over `-0`. No values gives
 * negative infinity, and any `NaN` input gives `NaN`.
 */
export function maximum(...values: Float[]): Float

/**
 * Restricts an `Int` to the inclusive interval between `minimum` and `maximum`.
 * @param value The candidate value.
 * @param minimum The lower bound.
 * @param maximum The upper bound.
 * @returns `value` when it lies within the interval, otherwise the nearest bound.
 * @trap If `minimum` is greater than `maximum`.
 */
export function clamp(value: Int, minimum: Int, maximum: Int): Int

/**
 * Restricts a `Float` to the inclusive interval between `minimum` and `maximum`.
 * @param value The candidate value.
 * @param minimum The lower bound.
 * @param maximum The upper bound.
 * @returns `value` when it lies within the interval, otherwise the nearest bound.
 * `NaN` inputs propagate.
 * @trap If `minimum` is greater than `maximum`.
 */
export function clamp(value: Float, minimum: Float, maximum: Float): Float

/**
 * Rounds a `Float` toward positive infinity.
 * @param value The number to round.
 * @returns The least integer at least `value`. Inputs between `-1` and `0`
 * give `-0`. Infinities and `NaN` pass through.
 */
export function ceiling(value: Float): Float

/**
 * Rounds a `Float` toward negative infinity.
 * @param value The number to round.
 * @returns The greatest integer at most `value`. Signed zeros, infinities,
 * and `NaN` pass through.
 */
export function floor(value: Float): Float

/**
 * Rounds a `Float` to the nearest integer, breaking ties toward positive
 * infinity.
 * @param value The number to round.
 * @returns The nearest integer. Inputs in `[-0.5, 0)` give `-0`. Infinities
 * and `NaN` pass through.
 * @example `round(-1.5)` returns `-1`.
 */
export function round(value: Float): Float

/**
 * Discards the fractional part of a `Float`, rounding toward zero.
 * @param value The number whose fractional part to discard.
 * @returns The integer part, preserving the sign of zero. Infinities and `NaN`
 * pass through.
 * @example `truncate(-1.9)` returns `-1`.
 */
export function truncate(value: Float): Float

/**
 * Raises a base to a power.
 * @param base The number to exponentiate.
 * @param exponent The power to apply.
 * @returns The power. A zero exponent gives `1` even with a `NaN` base.
 * Negative finite bases with finite, non-integer exponents give `NaN`, as do
 * bases of `±1` with an infinite exponent.
 * @example `power(2, -3)` returns `0.125`.
 */
export function power(base: Float, exponent: Float): Float

/**
 * Returns the nonnegative square root of a number.
 * @param value The radicand.
 * @returns The nonnegative square root. Negative inputs give `NaN`, and `-0`
 * gives `-0`.
 */
export function squareRoot(value: Float): Float

/**
 * Returns the real cube root of a number.
 * @param value The radicand, including negative numbers.
 * @returns The real cube root, preserving signed zero and infinities.
 * @example `cubeRoot(-8)` returns `-2`.
 */
export function cubeRoot(value: Float): Float

/**
 * Computes the Euclidean length of a vector while avoiding unnecessary
 * intermediate overflow and underflow.
 * @param values The vector coordinates, in any dimension.
 * @returns The square root of the sum of the squares. No coordinates gives
 * `+0`. An infinite coordinate takes precedence over `NaN`.
 * @example `hypotenuse(3, 4)` returns `5`.
 */
export function hypotenuse(...values: Float[]): Float

/**
 * Consumes numbers in iteration order and rounds their exact finite sum once.
 * @param items A numeric iterable, such as an `Array<Float>` or `Set<Float>`.
 * @returns The rounded sum. Empty input and input containing only `-0` give
 * `-0`. Any `NaN` or a mixture of opposing infinities gives `NaN`. Infinity of
 * a single sign takes precedence over finite terms.
 * @example `sumPrecise([1e20, 1.0, -1e20])` returns `1`.
 */
export function sumPrecise(items: Iterable<Float>): Float

/**
 * Computes Euler's number raised to a power.
 * @param value The exponent applied to Euler's number.
 * @returns Euler's number raised to `value`. Negative infinity gives `+0` and
 * positive infinity gives positive infinity.
 */
export function exponential(value: Float): Float

/**
 * Computes Euler's number raised to a power minus one, retaining accuracy near
 * zero.
 * @param value The exponent applied to Euler's number.
 * @returns The result, preserving signed zero. Negative infinity gives `-1`.
 * @example `exponentialMinusOne(1e-16)` returns approximately `1e-16`.
 */
export function exponentialMinusOne(value: Float): Float

/**
 * Computes the natural logarithm of a positive number.
 * @param value A positive number.
 * @returns The natural logarithm. Either signed zero gives negative infinity,
 * negative values give `NaN`, and `1` gives `+0`.
 */
export function naturalLogarithm(value: Float): Float

/**
 * Computes the natural logarithm of `1 + value`, retaining precision when
 * adding one would round away a small input.
 * @param value The offset from `1`.
 * @returns The natural logarithm, preserving signed zero. `-1` gives negative
 * infinity and smaller values give `NaN`.
 * @example `naturalLogarithmOnePlus(1e-16)` returns approximately `1e-16`.
 */
export function naturalLogarithmOnePlus(value: Float): Float

/**
 * Computes the base-2 logarithm of a positive number.
 * @param value A positive number.
 * @returns The base-2 logarithm. Either signed zero gives negative infinity,
 * and negative values give `NaN`.
 */
export function logarithm2(value: Float): Float

/**
 * Computes the base-10 logarithm of a positive number.
 * @param value A positive number.
 * @returns The base-10 logarithm. Either signed zero gives negative infinity,
 * and negative values give `NaN`.
 */
export function logarithm10(value: Float): Float

/**
 * Computes the sine of an angle in radians.
 * @param value An angle in radians.
 * @returns The sine in `[-1, 1]`, preserving signed zero. Infinities give `NaN`.
 */
export function sine(value: Float): Float

/**
 * Computes the cosine of an angle in radians.
 * @param value An angle in radians.
 * @returns The cosine in `[-1, 1]`. Either signed zero gives `1` and
 * infinities give `NaN`.
 */
export function cosine(value: Float): Float

/**
 * Computes the tangent of an angle in radians.
 * @param value An angle in radians.
 * @returns The tangent, preserving signed zero. Infinities give `NaN`.
 */
export function tangent(value: Float): Float

/**
 * Computes the arcsine of a value.
 * @param value A sine in the interval `[-1, 1]`.
 * @returns The angle in radians in `[-π/2, π/2]`, or `NaN` outside the domain.
 * The sign of zero is preserved.
 */
export function arcSine(value: Float): Float

/**
 * Computes the arccosine of a value.
 * @param value A cosine in the interval `[-1, 1]`.
 * @returns The angle in radians in `[0, π]`, or `NaN` outside the domain.
 */
export function arcCosine(value: Float): Float

/**
 * Computes the arctangent of a value.
 * @param value A tangent value.
 * @returns The angle in radians in `[-π/2, π/2]`. Infinities give the
 * corresponding endpoint, and signed zero is preserved.
 */
export function arcTangent(value: Float): Float

/**
 * Computes the angle from the positive x-axis to the point `(x, y)`.
 * @param y The vertical coordinate, passed first.
 * @param x The horizontal coordinate.
 * @returns The angle in radians in `[-π, π]`, with the quadrant determined by
 * both signs, including signed zeros. Returns `NaN` if either input is `NaN`.
 * @example `arcTangent2(1, 0)` returns `π/2`.
 */
export function arcTangent2(y: Float, x: Float): Float

/**
 * Computes the hyperbolic sine of a value.
 * @param value The argument of the hyperbolic sine.
 * @returns The hyperbolic sine, preserving signed zero and infinities.
 */
export function hyperbolicSine(value: Float): Float

/**
 * Computes the hyperbolic cosine of a value.
 * @param value The argument of the hyperbolic cosine.
 * @returns The hyperbolic cosine, at least `1` for finite inputs. Either
 * infinity gives positive infinity.
 */
export function hyperbolicCosine(value: Float): Float

/**
 * Computes the hyperbolic tangent of a value.
 * @param value The argument of the hyperbolic tangent.
 * @returns The hyperbolic tangent in `[-1, 1]`, preserving signed zero.
 * Infinities give the endpoint of the same sign.
 */
export function hyperbolicTangent(value: Float): Float

/**
 * Computes the inverse hyperbolic sine of a value.
 * @param value A hyperbolic sine value.
 * @returns The inverse hyperbolic sine, preserving signed zero and infinities.
 */
export function inverseHyperbolicSine(value: Float): Float

/**
 * Computes the inverse hyperbolic cosine of a value.
 * @param value A hyperbolic cosine at least `1`.
 * @returns The nonnegative inverse hyperbolic cosine. `1` gives `+0`, positive
 * infinity gives positive infinity, and values below `1` give `NaN`.
 */
export function inverseHyperbolicCosine(value: Float): Float

/**
 * Computes the inverse hyperbolic tangent of a value.
 * @param value A hyperbolic tangent in the interval `[-1, 1]`.
 * @returns The inverse hyperbolic tangent. At `±1` the result is the
 * corresponding infinity. Values outside the domain produce `NaN`.
 */
export function inverseHyperbolicTangent(value: Float): Float

/**
 * Draws from the host's implementation-defined random number source.
 * @returns An approximately uniform `Float` in `[0, 1)`, suitable for
 * non-cryptographic sampling.
 * @example `floor(random() * 6) + 1` produces an integer from `1` to `6`.
 */
export function random(): Float

/**
 * Draws an integer from the inclusive range between `minimum` and `maximum`.
 * @param minimum The inclusive lower bound.
 * @param maximum The inclusive upper bound.
 * @returns An approximately uniform `Int` in `[minimum, maximum]`.
 * @trap If `minimum` is greater than `maximum`.
 */
export function random(minimum: Int, maximum: Int): Int
