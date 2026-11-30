//! Utility standard library module (`std/utils`).
//!
//! Import these utilities explicitly. The declarations describe runtime
//! contracts adapted from ECMAScript and the WHATWG Console Standard.

import type { Nullable, Optional, RangeError, SyntaxError, TypeError, Union } from "std"
import type { Promise } from "std/async"
import type { Array, Iterable, ReadonlyArray } from "std/collections"

/**
 * Mathematical constants and operations on primitive `Number` values.
 * Transcendental functions are approximate. Individual operations define how
 * they handle `NaN`, signed zero, and infinities.
 */
interface MathOperations {
  /** Euler's number, the base of the natural logarithm, approximately 2.71828. */
  readonly E: Number

  /** Natural logarithm of 10, approximately 2.30259. */
  readonly LN10: Number

  /** Natural logarithm of 2, approximately 0.69315. */
  readonly LN2: Number

  /** Base-2 logarithm of `E`, approximately 1.44270. */
  readonly LOG2E: Number

  /** Base-10 logarithm of `E`, approximately 0.43429. */
  readonly LOG10E: Number

  /** Ratio of a circle's circumference to its diameter, approximately 3.14159. */
  readonly PI: Number

  /** Square root of one half, approximately 0.70711. */
  readonly SQRT1_2: Number

  /** Square root of 2, approximately 1.41421. */
  readonly SQRT2: Number

  /**
   * @param value The number whose magnitude to compute.
   * @returns The magnitude, with `-0` becoming `+0` and either infinity becoming
   * positive infinity. `NaN` propagates.
   */
  abs(value: Number): Number

  /**
   * @param value A cosine in the interval `[-1, 1]`.
   * @returns The angle in radians in `[0, π]`, or `NaN` outside the domain.
   */
  acos(value: Number): Number

  /**
   * @param value A hyperbolic cosine at least `1`.
   * @returns The nonnegative inverse hyperbolic cosine. `1` gives `+0`, positive
   * infinity gives positive infinity, and values below `1` give `NaN`.
   */
  acosh(value: Number): Number

  /**
   * @param value A sine in the interval `[-1, 1]`.
   * @returns The angle in radians in `[-π/2, π/2]`, or `NaN` outside the domain.
   * The sign of zero is preserved.
   */
  asin(value: Number): Number

  /**
   * @param value A hyperbolic sine.
   * @returns The inverse hyperbolic sine, preserving signed zero and infinities.
   */
  asinh(value: Number): Number

  /**
   * @param value A tangent.
   * @returns The angle in radians in `[-π/2, π/2]`. The endpoints correspond to
   * infinities. Signed zero is preserved.
   */
  atan(value: Number): Number

  /**
   * @param value A hyperbolic tangent in the interval `[-1, 1]`.
   * @returns The inverse hyperbolic tangent. At `±1` the result is the
   * corresponding infinity. Values outside the domain produce `NaN`.
   */
  atanh(value: Number): Number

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
  atan2(y: Number, x: Number): Number

  /**
   * @param value The radicand, including negative numbers.
   * @returns Its real cube root, preserving signed zero and infinities.
   * @example
   * Math.cbrt(-8) // -2
   */
  cbrt(value: Number): Number

  /**
   * @param value The number to round toward positive infinity.
   * @returns The least integer at least `value`. Inputs between `-1` and `0`
   * give `-0`. Infinities and `NaN` pass through.
   */
  ceil(value: Number): Number

  /**
   * Counts the leading zero bits in an unsigned 32-bit integer.
   * @param value Truncated toward zero and reduced modulo 2^32. Non-finite
   * inputs are treated as zero.
   * @returns A count from `0` to `32`, with `32` for an all-zero bit pattern.
   * @example
   * Math.clz32(1) // 31
   */
  clz32(value: Number): Number

  /**
   * @param value An angle in radians.
   * @returns Its cosine in `[-1, 1]`. Either signed zero gives `1` and infinities
   * give `NaN`.
   */
  cos(value: Number): Number

  /**
   * @param value The argument of the hyperbolic cosine.
   * @returns The hyperbolic cosine, at least `1` for finite inputs. Either
   * infinity gives positive infinity.
   */
  cosh(value: Number): Number

  /**
   * @param value The exponent applied to Euler's number `E`.
   * @returns `E` raised to `value`. Negative infinity gives `+0` and positive
   * infinity gives positive infinity.
   */
  exp(value: Number): Number

  /**
   * Computes `E` raised to `value` minus one, with better accuracy near zero
   * than subtracting one from a separately rounded exponential.
   * @param value The exponent applied to `E`.
   * @returns The result, preserving signed zero. Negative infinity gives `-1`.
   * @example
   * Math.expm1(1e-16) // Approximately 1e-16
   */
  expm1(value: Number): Number

  /**
   * @param value The number to round toward negative infinity.
   * @returns The greatest integer at most `value`. Signed zeros, infinities,
   * and `NaN` pass through.
   */
  floor(value: Number): Number

  /**
   * Rounds to IEEE 754 binary16, with ties rounded to even.
   * @param value The number to round.
   * @returns The rounded value as a `Number`. Very small magnitudes can
   * underflow to signed zero and large magnitudes can overflow to infinity.
   * @example
   * Math.f16round(1.00048828125) // 1, the even endpoint of the tie
   */
  f16round(value: Number): Number

  /**
   * Rounds to IEEE 754 binary32, with ties rounded to even.
   * @param value The number to round.
   * @returns The rounded value as a `Number`, preserving signed zero, infinities,
   * and `NaN`.
   * @example
   * Math.fround(16777217) // 16777216
   */
  fround(value: Number): Number

  /**
   * Computes the Euclidean length of a vector while avoiding unnecessary
   * intermediate overflow and underflow.
   * @param values The vector coordinates, in any dimension.
   * @returns The square root of the sum of the squares. No coordinates gives
   * `+0`. An infinite coordinate takes precedence over `NaN`.
   * @example
   * Math.hypot(3, 4) // 5
   */
  hypot(...values: Array<Number>): Number

  /**
   * Multiplies the low 32 bits of two integers.
   * @param left The first operand, truncated and reduced modulo 2^32.
   * @param right The second operand, converted the same way.
   * @returns The low 32 bits of the product interpreted as a signed integer.
   * Non-finite operands contribute zero.
   * @example
   * Math.imul(0xffffffff, 5) // -5
   */
  imul(left: Number, right: Number): Number

  /**
   * @param value A positive number.
   * @returns Its natural logarithm. Either signed zero gives negative infinity,
   * negative values give `NaN`, and `1` gives `+0`.
   */
  log(value: Number): Number

  /**
   * Computes the natural logarithm of `1 + value`, retaining precision when
   * adding one would round away a small input.
   * @param value The offset from `1`.
   * @returns The natural logarithm, preserving signed zero. `-1` gives negative
   * infinity and smaller values give `NaN`.
   * @example
   * Math.log1p(1e-16) // Approximately 1e-16
   */
  log1p(value: Number): Number

  /**
   * @param value A positive number.
   * @returns Its base-10 logarithm. Either signed zero gives negative infinity
   * and negative values give `NaN`.
   */
  log10(value: Number): Number

  /**
   * @param value A positive number.
   * @returns Its base-2 logarithm. Either signed zero gives negative infinity
   * and negative values give `NaN`.
   */
  log2(value: Number): Number

  /**
   * @param values Zero or more candidate numbers.
   * @returns The greatest input, preferring `+0` over `-0`. An empty list gives
   * negative infinity and any `NaN` input gives `NaN`.
   */
  max(...values: Array<Number>): Number

  /**
   * @param values Zero or more candidate numbers.
   * @returns The least input, preferring `-0` over `+0`. An empty list gives
   * positive infinity and any `NaN` input gives `NaN`.
   */
  min(...values: Array<Number>): Number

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
  pow(base: Number, exponent: Number): Number

  /**
   * Draws from the host's implementation-defined random number source.
   * @returns An approximately uniform `Number` in `[0, 1)`, suitable for
   * non-cryptographic sampling.
   * @example
   * Math.floor(Math.random() * 6) + 1 // An integer from 1 to 6
   */
  random(): Number

  /**
   * @param value The number to round to the nearest integer.
   * @returns The nearest integer, breaking ties toward positive infinity.
   * Inputs in `[-0.5, 0)` give `-0`. Infinities and `NaN` pass through.
   * @example
   * Math.round(-1.5) // -1
   */
  round(value: Number): Number

  /**
   * @param value The number whose sign to inspect.
   * @returns `-1` for negative inputs and `1` for positive inputs. Signed zeros
   * and `NaN` pass through.
   */
  sign(value: Number): Number

  /**
   * @param value An angle in radians.
   * @returns Its sine in `[-1, 1]`, preserving signed zero. Infinities give `NaN`.
   */
  sin(value: Number): Number

  /**
   * @param value The argument of the hyperbolic sine.
   * @returns The hyperbolic sine, preserving signed zero and infinities.
   */
  sinh(value: Number): Number

  /**
   * @param value A nonnegative radicand.
   * @returns Its nonnegative square root. Negative inputs give `NaN`, and `-0`
   * gives `-0`.
   */
  sqrt(value: Number): Number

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
  sumPrecise(items: Union<ReadonlyArray<Number>, Iterable<Number>>): Number

  /**
   * @param value An angle in radians.
   * @returns Its tangent, preserving signed zero. Infinities give `NaN`.
   */
  tan(value: Number): Number

  /**
   * @param value The argument of the hyperbolic tangent.
   * @returns The hyperbolic tangent in `[-1, 1]`, preserving signed zero.
   * Infinities give the endpoint of the same sign.
   */
  tanh(value: Number): Number

  /**
   * @param value The number whose fractional part to discard.
   * @returns The integer part rounded toward zero, preserving the sign of zero.
   * Infinities and `NaN` pass through.
   * @example
   * Math.trunc(-1.9) // -1
   */
  trunc(value: Number): Number
}

/** Mathematical constants and operations. Import `Math` from `std/utils`. */
export declare const Math: MathOperations

/** A timestamp in epoch milliseconds, text accepted by `Date.parse`, or a date to copy. */
type DateInput = Union<Union<Number, String>, Date>

/**
 * A mutable instant stored as whole milliseconds since `1970-01-01T00:00:00Z`.
 * The valid range is ±8,640,000,000,000,000 milliseconds, inclusive. An invalid
 * date stores `NaN`. Setters update the instance, so aliases see the change.
 *
 * Local methods use the host time zone. When local components describe an
 * ambiguous time in a clock overlap, the earlier instant is used. For a time
 * in a clock gap, the local time is advanced by the size of the gap.
 *
 * Component setters normalize overflow into adjacent days, months, or years.
 * Fractional components are truncated toward zero. Non-finite inputs, an
 * explicit `undefined` for an optional component, and out-of-range results
 * produce `NaN`. An omitted component uses the default described by the method.
 *
 * Construction with or without `new` yields a `Date` instance. Locale
 * formatting uses host defaults. Selecting locales and formatting options
 * requires a separate ECMA-402 contract.
 */
export declare class Date {
  /** Creates a new date initialized from the current wall-clock time. */
  constructor()

  /**
   * Creates a date from an epoch timestamp, text, or a snapshot of another date.
   * @param value A millisecond timestamp, a string interpreted by `Date.parse`,
   * or a `Date` whose stored time is copied. Fractional milliseconds are
   * truncated toward zero. An invalid input creates a date storing `NaN`.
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
  constructor(year: Number, monthIndex: Number, day?: Number, hours?: Number, minutes?: Number, seconds?: Number, milliseconds?: Number)

  /**
   * Reads the host's current wall clock, which may be adjusted between calls.
   * @returns The current UTC time in epoch milliseconds.
   */
  static now(): Number

  /**
   * Parses the ECMAScript date-time string format, including expanded years.
   * A date-only string without an offset denotes UTC. A date-time string
   * without an offset uses the host time zone. A whole-second timestamp
   * should round-trip through the same host's `toString` and `toUTCString`
   * output. Other formats are host dependent.
   * @param text The date or date-time string.
   * @returns UTC epoch milliseconds, or `NaN` for an unrecognized or
   * out-of-range date.
   * @example
   * Date.parse("1970-01-01") // 0
   */
  static parse(text: String): Number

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
   * @returns UTC epoch milliseconds, or `NaN` for invalid component input or a
   * result outside the representable time range.
   * @example
   * Date.UTC(1970) // 0
   * Date.UTC(1970, 0, 2) // 86400000
   */
  static UTC(year: Number, monthIndex?: Number, day?: Number, hours?: Number, minutes?: Number, seconds?: Number, milliseconds?: Number): Number

  /** Returns the local day of the month, `1` through `31`, or `NaN` if invalid. */
  getDate(): Number

  /** Returns the local day of the week, `0` for Sunday through `6` for Saturday, or `NaN` if invalid. */
  getDay(): Number

  /** Returns the full local year, including years before `0`, or `NaN` if invalid. */
  getFullYear(): Number

  /** Returns the local hour on a 24-hour clock, `0` through `23`, or `NaN` if invalid. */
  getHours(): Number

  /** Returns the local millisecond within the second, `0` through `999`, or `NaN` if invalid. */
  getMilliseconds(): Number

  /** Returns the local minute within the hour, `0` through `59`, or `NaN` if invalid. */
  getMinutes(): Number

  /** Returns the local month, `0` for January through `11` for December, or `NaN` if invalid. */
  getMonth(): Number

  /** Returns the local second within the minute, `0` through `59`, or `NaN` if invalid. */
  getSeconds(): Number

  /** Returns UTC epoch milliseconds, including negative values before the epoch, or `NaN` if invalid. */
  getTime(): Number

  /**
   * @returns UTC minus local time in minutes at the stored instant, or `NaN`
   * if invalid. The offset can vary across dates with daylight saving time.
   * @example
   * new Date(0).getTimezoneOffset() // 300 in a zone at UTC−05:00 at the epoch
   */
  getTimezoneOffset(): Number

  /** Returns the UTC day of the month, `1` through `31`, or `NaN` if invalid. */
  getUTCDate(): Number

  /** Returns the UTC day of the week, `0` for Sunday through `6` for Saturday, or `NaN` if invalid. */
  getUTCDay(): Number

  /** Returns the full UTC year, including years before `0`, or `NaN` if invalid. */
  getUTCFullYear(): Number

  /** Returns the UTC hour on a 24-hour clock, `0` through `23`, or `NaN` if invalid. */
  getUTCHours(): Number

  /** Returns the UTC millisecond within the second, `0` through `999`, or `NaN` if invalid. */
  getUTCMilliseconds(): Number

  /** Returns the UTC minute within the hour, `0` through `59`, or `NaN` if invalid. */
  getUTCMinutes(): Number

  /** Returns the UTC month, `0` for January through `11` for December, or `NaN` if invalid. */
  getUTCMonth(): Number

  /** Returns the UTC second within the minute, `0` through `59`, or `NaN` if invalid. */
  getUTCSeconds(): Number

  /**
   * Updates the day of the month in local time, retaining the time of day.
   * @param day The one-based day. `0` selects the last day of the previous month.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setDate(day: Number): Number

  /**
   * Updates the year and optional month and day in local time. An invalid
   * date uses local `1970-01-01 00:00:00.000` as the starting components.
   * @param year The full year, used literally even in the range `0` through `99`.
   * @param monthIndex The zero-based month, defaulting to the current month.
   * @param day The one-based day, defaulting to the current day of the month.
   * @returns The updated UTC timestamp, or `NaN` if the result is invalid.
   */
  setFullYear(year: Number, monthIndex?: Number, day?: Number): Number

  /**
   * Updates the local time of day, normalizing hours outside `0` through `23`
   * across date boundaries.
   * @param hours The hour on a 24-hour clock.
   * @param minutes The minute, defaulting to the current minute.
   * @param seconds The second, defaulting to the current second.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setHours(hours: Number, minutes?: Number, seconds?: Number, milliseconds?: Number): Number

  /**
   * Updates the local millisecond component.
   * @param milliseconds The millisecond within the second. A value of `1000`
   * advances to the next second at millisecond `0`.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setMilliseconds(milliseconds: Number): Number

  /**
   * Updates the local minute and optional subcomponents. Overflow carries
   * into adjacent hours.
   * @param minutes The minute within the hour.
   * @param seconds The second, defaulting to the current second.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setMinutes(minutes: Number, seconds?: Number, milliseconds?: Number): Number

  /**
   * Updates the local month and optional day, retaining the time of day.
   * @param monthIndex The zero-based month. Values outside `0` through `11`
   * roll into adjacent years.
   * @param day The one-based day, defaulting to the current day of the month.
   * A day past the end of the selected month carries into the next month.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setMonth(monthIndex: Number, day?: Number): Number

  /**
   * Updates the local second and optional millisecond.
   * @param seconds The second within the minute. A value of `60` advances into
   * the next minute.
   * @param milliseconds The millisecond, defaulting to the current millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setSeconds(seconds: Number, milliseconds?: Number): Number

  /**
   * Replaces the stored time, including on a previously invalid date.
   * @param time UTC milliseconds since the epoch, truncated toward zero.
   * @returns The stored timestamp, or `NaN` if `time` is non-finite or outside
   * the representable time range.
   */
  setTime(time: Number): Number

  /**
   * Updates the day of the month in UTC, retaining the UTC time of day.
   * @param day The one-based day. `0` selects the last day of the previous month.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   * @example
   * new Date(0).setUTCDate(2) // 86400000
   */
  setUTCDate(day: Number): Number

  /**
   * Updates the year and optional month and day in UTC. An invalid date uses
   * the epoch as the starting instant.
   * @param year The full year, used literally even in the range `0` through `99`.
   * @param monthIndex The zero-based month, defaulting to the current UTC month.
   * @param day The one-based day, defaulting to the current UTC day of the month.
   * @returns The updated UTC timestamp, or `NaN` if the result is invalid.
   */
  setUTCFullYear(year: Number, monthIndex?: Number, day?: Number): Number

  /**
   * Updates the UTC time of day, normalizing hours outside `0` through `23`
   * across date boundaries.
   * @param hours The hour on a 24-hour clock.
   * @param minutes The minute, defaulting to the current UTC minute.
   * @param seconds The second, defaulting to the current UTC second.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setUTCHours(hours: Number, minutes?: Number, seconds?: Number, milliseconds?: Number): Number

  /**
   * Updates the UTC millisecond component.
   * @param milliseconds The millisecond within the second. A value of `1000`
   * advances to the next second at millisecond `0`.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setUTCMilliseconds(milliseconds: Number): Number

  /**
   * Updates the UTC minute and optional subcomponents. Overflow carries into
   * adjacent hours.
   * @param minutes The minute within the hour.
   * @param seconds The second, defaulting to the current UTC second.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setUTCMinutes(minutes: Number, seconds?: Number, milliseconds?: Number): Number

  /**
   * Updates the UTC month and optional day, retaining the UTC time of day.
   * @param monthIndex The zero-based month. Values outside `0` through `11`
   * roll into adjacent years.
   * @param day The one-based day, defaulting to the current UTC day of the month.
   * A day past the end of the selected month carries into the next month.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setUTCMonth(monthIndex: Number, day?: Number): Number

  /**
   * Updates the UTC second and optional millisecond.
   * @param seconds The second within the minute. A value of `60` advances into
   * the next minute.
   * @param milliseconds The millisecond, defaulting to the current UTC millisecond.
   * @returns The updated UTC timestamp, or `NaN` if invalid.
   */
  setUTCSeconds(seconds: Number, milliseconds?: Number): Number

  /** Formats the local weekday, month, day, and year in English, or returns `"Invalid Date"`. */
  toDateString(): String

  /**
   * Formats the instant in UTC using the ECMAScript date-time string format.
   * Includes three millisecond digits and a `Z` suffix. Years outside `0000`
   * through `9999` use a sign and six digits.
   * @returns A promise that fulfills with the formatted string or rejects with
   * `RangeError` if the date is invalid.
   * @example
   * await new Date(0).toISOString() // "1970-01-01T00:00:00.000Z"
   */
  toISOString(): Promise<String, RangeError>

  /**
   * Provides the date's JSON scalar representation for explicit serialization.
   * @param key An optional serializer key, ignored by this method.
   * @returns The same UTC string as a successful `toISOString`, or `null` for
   * an invalid date.
   * @example
   * await JSON.stringify(new Date(0).toJSON())
   */
  toJSON(key?: unknown): Nullable<String>

  /** Formats the local calendar date in the host's current locale. Output is host dependent. */
  toLocaleDateString(): String

  /** Formats the local date and time in the host's current locale. Output is host dependent. */
  toLocaleString(): String

  /** Formats the local time of day in the host's current locale. Output is host dependent. */
  toLocaleTimeString(): String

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

  /** Returns the stored UTC timestamp in milliseconds, or `NaN` if invalid. */
  valueOf(): Number
}

/** Validated source text of a JSON primitive, created by `JSON.rawJSON`. */
interface RawJSON {
  /** The exact source text, including the original spelling of numbers and escapes. */
  readonly rawJSON: String
}

/**
 * JSON parsing and serialization. Recoverable syntax and serialization
 * failures are Promise rejections. Parsed JSON objects can be passed back to
 * `stringify` as opaque values. Their TSP representation, class-instance
 * mapping, and the holder semantics of reviver and replacer callbacks remain
 * open.
 */
interface JSONOperations {
  /**
   * Parses one complete JSON value. Spaces, tabs, carriage returns, and line
   * feeds are allowed around the value. Arrays become `Array<unknown>`.
   * Numbers may round or overflow. For a repeated object key, the last value wins.
   * @param text JSON text to decode.
   * @returns A promise that fulfills with an `unknown` value for the caller to
   * narrow or rejects with `SyntaxError` for malformed JSON.
   * @example
   * const value: unknown = await JSON.parse("42")
   * const incremented = match (value) {
   *   (numeric: Number) => numeric + 1,
   *   _ => 0,
   * }
   */
  parse(text: String): Promise<unknown, SyntaxError>

  /**
   * Serializes primitives, arrays, parsed JSON objects, and raw JSON fragments.
   * Non-finite numbers become `null` and `-0` is written as `0`. `undefined`,
   * symbols, and functions give `undefined` at the top level and `null` in
   * array positions, as do holes. Strings escape unpaired UTF-16 surrogates.
   * Raw fragments are inserted verbatim. Use `Date.toJSON` to convert a date
   * before serialization when working with the portable JSON contract.
   * @param value The value to encode.
   * @param replacer An optional list of object member keys to include, in
   * output order. Numeric keys are converted to strings and duplicates are
   * discarded. Array elements are serialized independently of the key list.
   * Omission or `null` includes all JSON object members.
   * @param space Indentation per level. A number is truncated toward zero and
   * clamped to zero through ten spaces, with `NaN` giving zero. A string
   * contributes its first ten UTF-16 code units. Use JSON whitespace for a
   * result that can be parsed again. Omission produces compact output.
   * @returns A promise that fulfills with the text or `undefined` as described
   * above. Cyclic data and `BigInt` values reject with `TypeError`.
   * @example
   * await JSON.stringify([1, true, null]) // "[1,true,null]"
   * const parsed = await JSON.parse('{"keep":1,"omit":2}')
   * await JSON.stringify(parsed, ["keep"]) // '{"keep":1}'
   */
  stringify(value: unknown, replacer?: Nullable<ReadonlyArray<Union<String, Number>>>, space?: Union<Number, String>): Promise<Optional<String>, TypeError>

  /**
   * Validates a JSON primitive for verbatim insertion by `stringify`. This can
   * preserve number text that would lose precision if parsed as a `Number`.
   * @param text Exactly one JSON string, number, Boolean, or `null`, without
   * surrounding whitespace.
   * @returns A promise that fulfills with the raw fragment. Empty or malformed
   * text, surrounding whitespace, arrays, and objects reject with `SyntaxError`.
   * @example
   * const raw = await JSON.rawJSON("9007199254740993")
   * await JSON.stringify([raw]) // "[9007199254740993]"
   */
  rawJSON(text: String): Promise<RawJSON, SyntaxError>

  /**
   * @param value A value to inspect.
   * @returns Whether `value` is a fragment created by `JSON.rawJSON`. Having a
   * `rawJSON` field alone does not confer this identity.
   */
  isRawJSON(value: unknown): Boolean
}

/** JSON text interchange with typed Promise rejections. Import `JSON` from `std/utils`. */
export declare const JSON: JSONOperations

/**
 * Host logging and diagnostics with state for counters, groups, and timers.
 * Output presentation and log filtering depend on the host. For formatted
 * logging, a leading string can use `%s`, `%d`, `%i`, and `%f` to consume
 * subsequent arguments. `%o` and `%O` can request host-specific inspection.
 */
interface Console {
  /**
   * Emits an assertion diagnostic when `condition` is false. Execution
   * continues after the diagnostic.
   * @param condition The condition to check, defaulting to `false`.
   * @param data Optional message and substitution values. The diagnostic
   * starts with a generic assertion failure message followed by this data.
   * @example
   * console.assert(Math.max(1, 2) == 2, "Unexpected maximum")
   */
  assert(condition?: Boolean, ...data: Array<unknown>): void

  /** Clears the active group stack and, where supported, the host's console display. */
  clear(): void

  /**
   * Emits a debug-level message, which the host may filter.
   * @param data Values to display, optionally starting with a format string.
   * An empty list produces no output.
   */
  debug(...data: Array<unknown>): void

  /**
   * Emits an error-level diagnostic.
   * @param data Values to display, optionally starting with a format string.
   * An empty list produces no output.
   */
  error(...data: Array<unknown>): void

  /**
   * Emits an informational message.
   * @param data Values to display, optionally starting with a format string.
   * An empty list produces no output.
   */
  info(...data: Array<unknown>): void

  /**
   * Emits a message at the default log level.
   * @param data Values to display, optionally starting with a format string.
   * An empty list produces no output.
   * @example
   * console.log("Processed %d records", 3)
   */
  log(...data: Array<unknown>): void

  /**
   * Displays rows and columns when the host can derive a table. Otherwise the
   * host logs the input directly.
   * @param tabularData The value to display, typically a collection of rows.
   * @param properties Optional column names from an array or synchronous iterable.
   * @example
   * console.table([[1, "first"], [2, "second"]])
   */
  table(tabularData?: unknown, properties?: Union<ReadonlyArray<String>, Iterable<String>>): void

  /**
   * Emits a host-formatted call stack at the call site.
   * @param data Optional label and substitution values for the trace.
   */
  trace(...data: Array<unknown>): void

  /**
   * Emits a warning-level diagnostic.
   * @param data Values to display, optionally starting with a format string.
   * An empty list produces no output.
   */
  warn(...data: Array<unknown>): void

  /**
   * Displays a value using the host's generic object inspection format.
   * @param item The value to inspect. Omission inspects `undefined`.
   * @param options Optional host-specific inspection settings, or `null` for
   * defaults. Supported settings depend on the host.
   */
  dir(item?: unknown, options?: Nullable<Object>): void

  /**
   * Displays DOM-capable values as a tree when the host supports it.
   * @param data Values to inspect. The host uses its ordinary inspection
   * format for other values.
   */
  dirxml(...data: Array<unknown>): void

  /**
   * Increments and prints a named counter. A new counter starts at `1` on
   * its first call.
   * @param label The counter name, defaulting to `"default"`.
   * @example
   * console.count("attempt") // attempt: 1
   * console.count("attempt") // attempt: 2
   */
  count(label?: String): void

  /**
   * Resets a named counter to zero. The host emits a diagnostic when the
   * counter has yet to be created.
   * @param label The counter name, defaulting to `"default"`.
   */
  countReset(label?: String): void

  /**
   * Opens a nested output group, initially expanded on interactive hosts.
   * Subsequent output belongs to this group until `groupEnd`.
   * @param data An optional formatted label. The host can supply a default.
   * @example
   * console.group("Startup")
   * console.log("Ready")
   * console.groupEnd()
   */
  group(...data: Array<unknown>): void

  /**
   * Opens a nested output group, initially collapsed on interactive hosts.
   * @param data An optional formatted label. The host can supply a default.
   */
  groupCollapsed(...data: Array<unknown>): void

  /** Closes the innermost group. With no active group, there is nothing to close. */
  groupEnd(): void

  /**
   * Starts a timer under the given label. A repeated label retains its start
   * time and can produce a host warning.
   * @param label The timer name, defaulting to `"default"`.
   * @example
   * console.time("load")
   * console.timeLog("load", "checkpoint")
   * console.timeEnd("load")
   */
  time(label?: String): void

  /**
   * Prints elapsed time for an active timer and keeps it running. The duration
   * format and treatment of an unknown label are host dependent.
   * @param label The timer name, defaulting to `"default"`.
   * @param data Extra values to display after the duration.
   */
  timeLog(label?: String, ...data: Array<unknown>): void

  /**
   * Prints elapsed time and removes the active timer, freeing its label for
   * reuse. The duration format and treatment of an unknown label are host dependent.
   * @param label The timer name, defaulting to `"default"`.
   */
  timeEnd(label?: String): void
}

/** Host logging and diagnostics. Import `console` from `std/utils`. */
export declare const console: Console
