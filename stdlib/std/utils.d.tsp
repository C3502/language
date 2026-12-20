/**
 * Utility standard library module (`std/utils`).
 *
 * Import these utilities explicitly. The declarations describe runtime
 * contracts adapted from ECMAScript.
 */

import type { Error } from "std"
import type { Nullable, Optional } from "std/types"
import type { Promise } from "std/async"
import type { Array, Iterable, ReadonlyArray } from "std/collections"

/**
 * Mathematical constants and operations on primitive `Float` values.
 * Transcendental functions are approximate. Individual operations define how
 * they handle `NaN`, signed zero, and infinities. Import `Math` from `std/utils`.
 */
export namespace Math {
  /**
   * Euler's number, the base of the natural logarithm, approximately 2.71828.
   */
  export const E: Float

  /**
   * Natural logarithm of 10, approximately 2.30259.
   */
  export const LN10: Float

  /**
   * Natural logarithm of 2, approximately 0.69315.
   */
  export const LN2: Float

  /**
   * Base-2 logarithm of `E`, approximately 1.44270.
   */
  export const LOG2E: Float

  /**
   * Base-10 logarithm of `E`, approximately 0.43429.
   */
  export const LOG10E: Float

  /**
   * Ratio of a circle's circumference to its diameter, approximately 3.14159.
   */
  export const PI: Float

  /**
   * Square root of one half, approximately 0.70711.
   */
  export const SQRT1_2: Float

  /**
   * Square root of 2, approximately 1.41421.
   */
  export const SQRT2: Float

  /**
   * @param value The number whose magnitude to compute.
   * @returns The magnitude, with `-0` becoming `+0` and either infinity becoming
   * positive infinity. `NaN` propagates.
   */
  export function abs(value: Float): Float

  /**
   * @param value A cosine in the interval `[-1, 1]`.
   * @returns The angle in radians in `[0, π]`, or `NaN` outside the domain.
   */
  export function acos(value: Float): Float

  /**
   * @param value A hyperbolic cosine at least `1`.
   * @returns The nonnegative inverse hyperbolic cosine. `1` gives `+0`, positive
   * infinity gives positive infinity, and values below `1` give `NaN`.
   */
  export function acosh(value: Float): Float

  /**
   * @param value A sine in the interval `[-1, 1]`.
   * @returns The angle in radians in `[-π/2, π/2]`, or `NaN` outside the domain.
   * The sign of zero is preserved.
   */
  export function asin(value: Float): Float

  /**
   * @param value A hyperbolic sine.
   * @returns The inverse hyperbolic sine, preserving signed zero and infinities.
   */
  export function asinh(value: Float): Float

  /**
   * @param value A tangent.
   * @returns The angle in radians in `[-π/2, π/2]`. The endpoints correspond to
   * infinities. Signed zero is preserved.
   */
  export function atan(value: Float): Float

  /**
   * @param value A hyperbolic tangent in the interval `[-1, 1]`.
   * @returns The inverse hyperbolic tangent. At `±1` the result is the
   * corresponding infinity. Values outside the domain produce `NaN`.
   */
  export function atanh(value: Float): Float

  /**
   * Computes the angle from the positive x-axis to the point `(x, y)`.
   * @param y The vertical coordinate, passed first.
   * @param x The horizontal coordinate.
   * @returns The angle in radians in `[-π, π]`, with the quadrant determined by
   * both signs, including signed zeros. Returns `NaN` if either input is `NaN`.
   * @example
   * Math.atan2(1, 0) // π/2
   * Math.atan2(-0, -1) // -π
   */
  export function atan2(y: Float, x: Float): Float

  /**
   * @param value The radicand, including negative numbers.
   * @returns Its real cube root, preserving signed zero and infinities.
   * @example
   * Math.cbrt(-8) // -2
   */
  export function cbrt(value: Float): Float

  /**
   * @param value The number to round toward positive infinity.
   * @returns The least integer at least `value`. Inputs between `-1` and `0`
   * give `-0`. Infinities and `NaN` pass through.
   */
  export function ceil(value: Float): Float

  /**
   * Counts the leading zero bits in an unsigned 32-bit integer.
   * @param value Integer whose low 32 bits are inspected.
   * @returns A count from `0` to `32`, with `32` for an all-zero bit pattern.
   * @example
   * Math.clz32(1) // 31
   */
  export function clz32(value: Int): Int

  /**
   * @param value An angle in radians.
   * @returns Its cosine in `[-1, 1]`. Either signed zero gives `1` and infinities
   * give `NaN`.
   */
  export function cos(value: Float): Float

  /**
   * @param value The argument of the hyperbolic cosine.
   * @returns The hyperbolic cosine, at least `1` for finite inputs. Either
   * infinity gives positive infinity.
   */
  export function cosh(value: Float): Float

  /**
   * @param value The exponent applied to Euler's number `E`.
   * @returns `E` raised to `value`. Negative infinity gives `+0` and positive
   * infinity gives positive infinity.
   */
  export function exp(value: Float): Float

  /**
   * Computes `E` raised to `value` minus one, with better accuracy near zero
   * than subtracting one from a separately rounded exponential.
   * @param value The exponent applied to `E`.
   * @returns The result, preserving signed zero. Negative infinity gives `-1`.
   * @example
   * Math.expm1(1e-16) // Approximately 1e-16
   */
  export function expm1(value: Float): Float

  /**
   * @param value The number to round toward negative infinity.
   * @returns The greatest integer at most `value`. Signed zeros, infinities,
   * and `NaN` pass through.
   */
  export function floor(value: Float): Float

  /**
   * Rounds to IEEE 754 binary16, with ties rounded to even.
   * @param value The number to round.
   * @returns The rounded value as a `Float`. Very small magnitudes can
   * underflow to signed zero and large magnitudes can overflow to infinity.
   * @example
   * Math.f16round(1.00048828125) // 1, the even endpoint of the tie
   */
  export function f16round(value: Float): Float

  /**
   * Rounds to IEEE 754 binary32, with ties rounded to even.
   * @param value The number to round.
   * @returns The rounded value as a `Float`, preserving signed zero, infinities,
   * and `NaN`.
   * @example
   * Math.fround(16777217) // 16777216
   */
  export function fround(value: Float): Float

  /**
   * Computes the Euclidean length of a vector while avoiding unnecessary
   * intermediate overflow and underflow.
   * @param values The vector coordinates, in any dimension.
   * @returns The square root of the sum of the squares. No coordinates gives
   * `+0`. An infinite coordinate takes precedence over `NaN`.
   * @example
   * Math.hypot(3, 4) // 5
   */
  export function hypot(...values: Array<Float>): Float

  /**
   * Multiplies the low 32 bits of two integers.
   * @param left The first operand; only its low 32 bits are used.
   * @param right The second operand; only its low 32 bits are used.
   * @returns The low 32 bits of the product interpreted as a signed integer.
   * @example
   * Math.imul(0xffffffff, 5) // -5
   */
  export function imul(left: Int, right: Int): Int

  /**
   * @param value A positive number.
   * @returns Its natural logarithm. Either signed zero gives negative infinity,
   * negative values give `NaN`, and `1` gives `+0`.
   */
  export function log(value: Float): Float

  /**
   * Computes the natural logarithm of `1 + value`, retaining precision when
   * adding one would round away a small input.
   * @param value The offset from `1`.
   * @returns The natural logarithm, preserving signed zero. `-1` gives negative
   * infinity and smaller values give `NaN`.
   * @example
   * Math.log1p(1e-16) // Approximately 1e-16
   */
  export function log1p(value: Float): Float

  /**
   * @param value A positive number.
   * @returns Its base-10 logarithm. Either signed zero gives negative infinity
   * and negative values give `NaN`.
   */
  export function log10(value: Float): Float

  /**
   * @param value A positive number.
   * @returns Its base-2 logarithm. Either signed zero gives negative infinity
   * and negative values give `NaN`.
   */
  export function log2(value: Float): Float

  /**
   * @param values Zero or more candidate numbers.
   * @returns The greatest input, preferring `+0` over `-0`. An empty list gives
   * negative infinity and any `NaN` input gives `NaN`.
   */
  export function max(...values: Array<Float>): Float

  /**
   * @param values Zero or more candidate numbers.
   * @returns The least input, preferring `-0` over `+0`. An empty list gives
   * positive infinity and any `NaN` input gives `NaN`.
   */
  export function min(...values: Array<Float>): Float

  /**
   * Raises a base to a power.
   * @param base The number to exponentiate.
   * @param exponent The power to apply.
   * @returns The power. A zero exponent gives `1` even with a `NaN` base.
   * Negative finite bases with finite, non-integer exponents give `NaN`, as
   * do bases of `±1` with an infinite exponent.
   * @example
   * Math.pow(2, -3) // 0.125
   */
  export function pow(base: Float, exponent: Float): Float

  /**
   * Draws from the host's implementation-defined random number source.
   * @returns An approximately uniform `Float` in `[0, 1)`, suitable for
   * non-cryptographic sampling.
   * @example
   * Math.floor(Math.random() * 6) + 1 // An integer from 1 to 6
   */
  export function random(): Float

  /**
   * @param value The number to round to the nearest integer.
   * @returns The nearest integer, breaking ties toward positive infinity.
   * Inputs in `[-0.5, 0)` give `-0`. Infinities and `NaN` pass through.
   * @example
   * Math.round(-1.5) // -1
   */
  export function round(value: Float): Float

  /**
   * @param value The number whose sign to inspect.
   * @returns `-1` for negative inputs and `1` for positive inputs. Signed zeros
   * and `NaN` pass through.
   */
  export function sign(value: Float): Float

  /**
   * @param value An angle in radians.
   * @returns Its sine in `[-1, 1]`, preserving signed zero. Infinities give `NaN`.
   */
  export function sin(value: Float): Float

  /**
   * @param value The argument of the hyperbolic sine.
   * @returns The hyperbolic sine, preserving signed zero and infinities.
   */
  export function sinh(value: Float): Float

  /**
   * @param value A nonnegative radicand.
   * @returns Its nonnegative square root. Negative inputs give `NaN`, and `-0`
   * gives `-0`.
   */
  export function sqrt(value: Float): Float

  /**
   * Consumes numbers in iteration order and rounds their exact finite sum once.
   * @param items A numeric array or synchronous iterable. Reaching 2^53 items
   * or receiving a nonnumeric item through unchecked input triggers a Trap.
   * @returns The rounded sum. Empty input and input containing only `-0` give
   * `-0`. Any `NaN` or a mixture of opposing infinities gives `NaN`.
   * Infinity of a single sign takes precedence over finite terms.
   * @example
   * Math.sumPrecise([1e20, 1, -1e20]) // 1
   */
  export function sumPrecise(items: ReadonlyArray<Float> | Iterable<Float>): Float

  /**
   * @param value An angle in radians.
   * @returns Its tangent, preserving signed zero. Infinities give `NaN`.
   */
  export function tan(value: Float): Float

  /**
   * @param value The argument of the hyperbolic tangent.
   * @returns The hyperbolic tangent in `[-1, 1]`, preserving signed zero.
   * Infinities give the endpoint of the same sign.
   */
  export function tanh(value: Float): Float

  /**
   * @param value The number whose fractional part to discard.
   * @returns The integer part rounded toward zero, preserving the sign of zero.
   * Infinities and `NaN` pass through.
   * @example
   * Math.trunc(-1.9) // -1
   */
  export function trunc(value: Float): Float
}

/**
 * A timestamp in epoch milliseconds, text accepted by `Date.parse`, or a date to copy.
 */
type DateInput = Int | String | Date

/**
 * A mutable instant stored as whole milliseconds since `1970-01-01T00:00:00Z`.
 * The valid range is ±8,640,000,000,000,000 milliseconds, inclusive. An invalid
 * date is represented by an implementation-defined invalid marker. Setters
 * update the instance, so aliases see the change.
 *
 * Local methods use the host time zone. When local components describe an
 * ambiguous time in a clock overlap, the earlier instant is used. For a time
 * in a clock gap, the local time is advanced by the size of the gap.
 *
 * Component setters normalize overflow into adjacent days, months, or years.
 * An explicit `undefined` for an optional component and out-of-range results
 * produce an invalid date. An omitted component uses the default described by
 * the method.
 *
 * Construction with or without `new` yields a `Date` instance. Localized
 * formatting is left to the future `std/intl` module.
 */
export declare class Date {
  /**
   * Creates a new date initialized from the current wall-clock time.
   */
  constructor()

  /**
   * Creates a date from an epoch timestamp, text, or a snapshot of another date.
   * @param value A millisecond timestamp, a string interpreted by `Date.parse`,
   * or a `Date` whose stored time is copied. Fractional milliseconds are
   * truncated toward zero. An invalid input creates an invalid date.
   * @example
   * const epoch = new Date("1970-01-01T00:00:00Z")
   * const copy = new Date(epoch)
   */
  constructor(value: DateInput)

  /**
   * Creates a date from components in the host time zone. The same
   * normalization and range rules as for component setters apply.
   * @param year The year. Integers from `0` to `99` map to `1900` through `1999`.
   * @param monthIndex The zero-based month, with `0` for January.
   * @param day The one-based day of the month, defaulting to `1`.
   * @param hours The hour, defaulting to `0`.
   * @param minutes The minute, defaulting to `0`.
   * @param seconds The second, defaulting to `0`.
   * @param milliseconds The millisecond, defaulting to `0`.
   * @example
   * const localMidnight = new Date(2024, 1, 29)
   */
  constructor(year: Int, monthIndex: Int, day?: Int, hours?: Int, minutes?: Int, seconds?: Int, milliseconds?: Int)

  /**
   * Reads the host's current wall clock, which may be adjusted between calls.
   * @returns The current UTC time in epoch milliseconds.
   */
  static now(): Int

  /**
   * Parses the ECMAScript date-time string format, including expanded years.
   * A date-only string without an offset denotes UTC. A date-time string
   * without an offset uses the host time zone. A whole-second timestamp
   * should round-trip through the same host's `toString` and `toUTCString`
   * output. Other formats are host dependent.
   * @param text The date or date-time string.
   * @returns UTC epoch milliseconds, or the implementation-defined invalid
   * marker for an unrecognized or out-of-range date.
   * @example
   * Date.parse("1970-01-01") // 0
   */
  static parse(text: String): Int

  /**
   * Computes a timestamp from civil time components interpreted in UTC.
   * Component overflow is normalized and fractional components are truncated.
   * @param year The year. Integers from `0` to `99` map to `1900` through `1999`.
   * @param monthIndex The zero-based month, defaulting to `0`.
   * @param day The one-based day of the month, defaulting to `1`.
   * @param hours The hour, defaulting to `0`.
   * @param minutes The minute, defaulting to `0`.
   * @param seconds The second, defaulting to `0`.
   * @param milliseconds The millisecond, defaulting to `0`.
   * @returns UTC epoch milliseconds, or the implementation-defined invalid
   * marker for invalid component input or a result outside the representable time range.
   * @example
   * Date.UTC(1970) // 0
   * Date.UTC(1970, 0, 2) // 86400000
   */
  static UTC(year: Int, monthIndex?: Int, day?: Int, hours?: Int, minutes?: Int, seconds?: Int, milliseconds?: Int): Int

  /**
   * Returns the local day of the month, `1` through `31`, or the implementation-defined invalid marker if invalid.
   */
  getDate(): Int

  /**
   * Returns the local day of the week, `0` for Sunday through `6` for Saturday, or the implementation-defined invalid marker if invalid.
   */
  getDay(): Int

  /**
   * Returns the full local year, including years before `0`, or the implementation-defined invalid marker if invalid.
   */
  getFullYear(): Int

  /**
   * Returns the local hour on a 24-hour clock, `0` through `23`, or the implementation-defined invalid marker if invalid.
   */
  getHours(): Int

  /**
   * Returns the local millisecond within the second, `0` through `999`, or the implementation-defined invalid marker if invalid.
   */
  getMilliseconds(): Int

  /**
   * Returns the local minute within the hour, `0` through `59`, or the implementation-defined invalid marker if invalid.
   */
  getMinutes(): Int

  /**
   * Returns the local month, `0` for January through `11` for December, or the implementation-defined invalid marker if invalid.
   */
  getMonth(): Int

  /**
   * Returns the local second within the minute, `0` through `59`, or the implementation-defined invalid marker if invalid.
   */
  getSeconds(): Int

  /**
   * Returns UTC epoch milliseconds, including negative values before the epoch, or the implementation-defined invalid marker if invalid.
   */
  getTime(): Int

  /**
   * @returns UTC minus local time in minutes at the stored instant, or the
   * implementation-defined invalid marker if invalid. The offset can vary across dates with daylight saving time.
   * @example
   * new Date(0).getTimezoneOffset() // 300 in a zone at UTC−05:00 at the epoch
   */
  getTimezoneOffset(): Int

  /**
   * Returns the UTC day of the month, `1` through `31`, or the implementation-defined invalid marker if invalid.
   */
  getUTCDate(): Int

  /**
   * Returns the UTC day of the week, `0` for Sunday through `6` for Saturday, or the implementation-defined invalid marker if invalid.
   */
  getUTCDay(): Int

  /**
   * Returns the full UTC year, including years before `0`, or the implementation-defined invalid marker if invalid.
   */
  getUTCFullYear(): Int

  /**
   * Returns the UTC hour on a 24-hour clock, `0` through `23`, or the implementation-defined invalid marker if invalid.
   */
  getUTCHours(): Int

  /**
   * Returns the UTC millisecond within the second, `0` through `999`, or the implementation-defined invalid marker if invalid.
   */
  getUTCMilliseconds(): Int

  /**
   * Returns the UTC minute within the hour, `0` through `59`, or the implementation-defined invalid marker if invalid.
   */
  getUTCMinutes(): Int

  /**
   * Returns the UTC month, `0` for January through `11` for December, or the implementation-defined invalid marker if invalid.
   */
  getUTCMonth(): Int

  /**
   * Returns the UTC second within the minute, `0` through `59`, or the implementation-defined invalid marker if invalid.
   */
  getUTCSeconds(): Int

  /**
   * Updates the day of the month in local time, retaining the time of day.
   * @param day The one-based day. `0` selects the last day of the previous month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setDate(day: Int): Int

  /**
   * Updates the year and optional month and day in local time. An invalid
   * date uses local `1970-01-01 00:00:00.000` as the starting components.
   * @param year The full year, used literally even in the range `0` through `99`.
   * @param monthIndex The zero-based month, defaulting to the current month.
   * @param day The one-based day, defaulting to the current day of the month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setFullYear(year: Int, monthIndex?: Int, day?: Int): Int

  /**
   * Updates the local time of day, normalizing hours outside `0` through `23`
   * across date boundaries.
   * @param hours The hour on a 24-hour clock.
   * @param minutes The minute, defaulting to the current minute.
   * @param seconds The second, defaulting to the current second.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setHours(hours: Int, minutes?: Int, seconds?: Int, milliseconds?: Int): Int

  /**
   * Updates the local millisecond component.
   * @param milliseconds The millisecond within the second. A value of `1000`
   * advances to the next second at millisecond `0`.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setMilliseconds(milliseconds: Int): Int

  /**
   * Updates the local minute and optional subcomponents. Overflow carries
   * into adjacent hours.
   * @param minutes The minute within the hour.
   * @param seconds The second, defaulting to the current second.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setMinutes(minutes: Int, seconds?: Int, milliseconds?: Int): Int

  /**
   * Updates the local month and optional day, retaining the time of day.
   * @param monthIndex The zero-based month. Values outside `0` through `11`
   * roll into adjacent years.
   * @param day The one-based day, defaulting to the current day of the month.
   * A day past the end of the selected month carries into the next month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setMonth(monthIndex: Int, day?: Int): Int

  /**
   * Updates the local second and optional millisecond.
   * @param seconds The second within the minute. A value of `60` advances into
   * the next minute.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setSeconds(seconds: Int, milliseconds?: Int): Int

  /**
   * Replaces the stored time, including on a previously invalid date.
   * @param time UTC milliseconds since the epoch, truncated toward zero.
   * @returns The stored timestamp, or the implementation-defined invalid marker
   * if `time` is outside the representable time range.
   */
  setTime(time: Int): Int

  /**
   * Updates the day of the month in UTC, retaining the UTC time of day.
   * @param day The one-based day. `0` selects the last day of the previous month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   * @example
   * new Date(0).setUTCDate(2) // 86400000
   */
  setUTCDate(day: Int): Int

  /**
   * Updates the year and optional month and day in UTC. An invalid date uses
   * the epoch as the starting instant.
   * @param year The full year, used literally even in the range `0` through `99`.
   * @param monthIndex The zero-based month, defaulting to the current UTC month.
   * @param day The one-based day, defaulting to the current UTC day of the month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCFullYear(year: Int, monthIndex?: Int, day?: Int): Int

  /**
   * Updates the UTC time of day, normalizing hours outside `0` through `23`
   * across date boundaries.
   * @param hours The hour on a 24-hour clock.
   * @param minutes The minute, defaulting to the current UTC minute.
   * @param seconds The second, defaulting to the current UTC second.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCHours(hours: Int, minutes?: Int, seconds?: Int, milliseconds?: Int): Int

  /**
   * Updates the UTC millisecond component.
   * @param milliseconds The millisecond within the second. A value of `1000`
   * advances to the next second at millisecond `0`.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCMilliseconds(milliseconds: Int): Int

  /**
   * Updates the UTC minute and optional subcomponents. Overflow carries into
   * adjacent hours.
   * @param minutes The minute within the hour.
   * @param seconds The second, defaulting to the current UTC second.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCMinutes(minutes: Int, seconds?: Int, milliseconds?: Int): Int

  /**
   * Updates the UTC month and optional day, retaining the UTC time of day.
   * @param monthIndex The zero-based month. Values outside `0` through `11`
   * roll into adjacent years.
   * @param day The one-based day, defaulting to the current UTC day of the month.
   * A day past the end of the selected month carries into the next month.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCMonth(monthIndex: Int, day?: Int): Int

  /**
   * Updates the UTC second and optional millisecond.
   * @param seconds The second within the minute. A value of `60` advances into
   * the next minute.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or the implementation-defined invalid marker if invalid.
   */
  setUTCSeconds(seconds: Int, milliseconds?: Int): Int

  /**
   * Formats the local weekday, month, day, and year in English, or returns `"Invalid Date"`.
   */
  toDateString(): String

  /**
   * Formats the instant in UTC using the ECMAScript date-time string format.
   * Includes three millisecond digits and a `Z` suffix. Years outside `0000`
   * through `9999` use a sign and six digits.
   * @returns A promise that fulfills with the formatted string or rejects with
   * `Error` if the date is invalid.
   * @example
   * await new Date(0).toISOString() // "1970-01-01T00:00:00.000Z"
   */
  toISOString(): Promise<String, Error>

  /**
   * Provides the date's JSON scalar representation for explicit serialization.
   * @param key An optional serializer key, ignored by this method.
   * @returns The same UTC string as a successful `toISOString`, or `null` for
   * an invalid date.
   * @example
   * await JSON.stringify(new Date(0).toJSON())
   */
  toJSON(key?: unknown): Nullable<String>

  /**
   * Formats the local weekday, date, and time with a GMT offset, or returns
   * `"Invalid Date"`. Use `toISOString` for a time-zone-independent format.
   */
  toString(): String

  /**
   * Formats the local time of day as `HH:mm:ss` followed by the GMT offset,
   * which can include a host-provided zone name. Returns `"Invalid Date"` for
   * an invalid date.
   */
  toTimeString(): String

  /**
   * Formats the UTC weekday, date, and time with a `GMT` suffix, or returns
   * `"Invalid Date"`.
   * @example
   * new Date(0).toUTCString() // "Thu, 01 Jan 1970 00:00:00 GMT"
   */
  toUTCString(): String

  /**
   * Returns the stored UTC timestamp in milliseconds, or the implementation-defined invalid marker if invalid.
   */
  valueOf(): Int
}

/**
 * JSON parsing and serialization. Recoverable syntax and serialization
 * failures are Promise rejections. Parsed JSON objects can be passed back to
 * `stringify` as opaque values. Their TSP representation, class-instance
 * mapping, and the holder semantics of reviver and replacer callbacks remain
 * open. Import `JSON` from `std/utils`.
 */
export namespace JSON {
  /**
   * Parses one complete JSON value. Spaces, tabs, carriage returns, and line
   * feeds are allowed around the value. Arrays become `Array<unknown>`.
   * Numbers are decoded as `Float` values and may round or overflow. For a repeated object key, the last value wins.
   * @param text JSON text to decode.
   * @returns A promise that fulfills with an `unknown` value for the caller to
   * narrow or rejects with `Error` for malformed JSON.
   * @example
   * const value: unknown = await JSON.parse("42")
   * const incremented = match (value) {
   *   (numeric: Float) => numeric + 1,
   *   _ => 0,
   * }
   */
  export function parse(text: String): Promise<unknown, Error>

  /**
   * Serializes primitives, arrays, and parsed JSON objects.
   * Non-finite numbers become `null` and `-0` is written as `0`. `undefined`,
   * symbols, and functions give `undefined` at the top level and `null` in
   * array positions, as do holes. Strings escape unpaired UTF-16 surrogates.
   * Use `Date.toJSON` to convert a date before serialization when working with
   * the portable JSON contract.
   * @param value The value to encode.
   * @param replacer An optional list of object member keys to include, in
   * output order. Numeric keys are converted to strings and duplicates are
   * discarded. Array elements are serialized independently of the key list.
   * Omission or `null` includes all JSON object members.
   * @param space Indentation per level. An `Int` is truncated toward zero and
   * clamped to zero through ten spaces. A `String` contributes its first ten
   * UTF-16 code units. Use JSON whitespace for a result that can be parsed
   * again. Omission produces compact output.
   * @returns A promise that fulfills with the text or `undefined` as described
   * above. Cyclic data rejects with `Error`.
   * @example
   * await JSON.stringify([1, true, null]) // "[1,true,null]"
   * const parsed = await JSON.parse('{"keep":1,"omit":2}')
   * await JSON.stringify(parsed, ["keep"]) // '{"keep":1}'
   */
  export function stringify(value: unknown, replacer?: Nullable<ReadonlyArray<String | Int | Float>>, space?: Int | String): Promise<Optional<String>, Error>
}
