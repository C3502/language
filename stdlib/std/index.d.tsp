//! Core standard library module (`std`).
//!
//! This file is an ambient declaration surface. Every exported entity is a
//! signature only: there are no function bodies, constructors with runtime
//! statements or initialized variables. Implementations are
//! supplied by the compiler/runtime and are not part of this source file.
//!
//! `Number`, `String`, `Boolean`, `BigInt`, `Symbol`, and `Object` are also
//! Prelude members. They are available without an import, but an explicit
//! import aliases the same canonical declarations.

import type { InterfaceDeclaration, Node } from "std/ast"
import type { Awaitable } from "std/async"
import type { Iterable, Iterator } from "std/collections"
import type { Array, IndexedArraySource, IteratorObject, ReadonlyArray } from "std/collections"

/**
 * A primitive number with IEEE 754 binary64 semantics, including signed
 * zeros, infinities, and `NaN`. Methods operate directly on the value.
 *
 * Call `Number(value?)` for explicit conversion. Omission yields `+0`.
 * Conversion reads a numeric string in full and yields `NaN` for invalid
 * numeric text. Converting a large `BigInt` can lose precision.
 * @trap If the supplied value has no supported conversion to `Number`.
 * @example `Number("18") + 2` yields `20`.
 * @see https://tc39.es/ecma262/2026/multipage/numbers-and-dates.html#sec-number-objects
 */
export declare class Number {
  /** Blocks construction with `new` and keeps numeric values primitive. */
  private constructor()

  /** The gap from `1` to the next representable value, exactly `2 ** -52`. */
  static readonly EPSILON: Number

  /** Upper bound for safe integers, `9007199254740991` (`2 ** 53 - 1`). */
  static readonly MAX_SAFE_INTEGER: Number

  /** Largest finite positive value, approximately `1.7976931348623157e308`. */
  static readonly MAX_VALUE: Number

  /** Lower bound for safe integers, `-9007199254740991` (`-(2 ** 53 - 1)`). */
  static readonly MIN_SAFE_INTEGER: Number

  /**
   * Smallest positive representable value. With binary64 subnormal values
   * this is `2 ** -1074`, approximately `5e-324`.
   */
  static readonly MIN_VALUE: Number

  /** The numeric result of an invalid operation such as `0 / 0`. Test with `Number.isNaN`. */
  static readonly NaN: Number

  /** Negative infinity, below every finite number. Negative overflow can produce it. */
  static readonly NEGATIVE_INFINITY: Number

  /** Positive infinity, above every finite number. Positive overflow can produce it. */
  static readonly POSITIVE_INFINITY: Number

  /**
   * Tests finiteness without converting the input.
   * @param value The value to inspect.
   * @returns `true` for any finite `Number`, including both signed zeros.
   * Non-numbers, infinities, and `NaN` return `false`.
   * @example `Number.isFinite("42")` is `false`, while `Number.isFinite(42)` is `true`.
   */
  static isFinite(value: unknown): Boolean

  /**
   * Tests whether the stored numeric value is integral, without conversion.
   * @param value The value to inspect.
   * @returns `true` for a finite `Number` with no fractional part, including
   * either zero. Rounding before the call can make an input integral.
   * @example `Number.isInteger(2.5)` is `false`, while `Number.isInteger(2)` is `true`.
   */
  static isInteger(value: unknown): Boolean

  /**
   * Recognizes the `NaN` value without converting the input.
   * @param value The value to inspect.
   * @returns `true` only when `value` is numeric `NaN`.
   * @example `Number.isNaN(Number.NaN)` is `true` and `Number.isNaN("NaN")` is `false`.
   */
  static isNaN(value: unknown): Boolean

  /**
   * Tests whether a value is a `Number` that represents a distinct integer
   * within the safe range. The input is used without conversion.
   * @param value The value to inspect.
   * @returns `true` for integral numbers from `MIN_SAFE_INTEGER` through
   * `MAX_SAFE_INTEGER`, inclusive.
   * @example `Number.isSafeInteger(Number.MAX_SAFE_INTEGER + 1)` is `false`.
   */
  static isSafeInteger(value: unknown): Boolean

  /**
   * Reads the longest decimal numeric prefix after leading whitespace.
   * The prefix may have a sign, decimal point, exponent, or the literal
   * `Infinity`. Trailing text after the valid prefix is ignored.
   * @param text The string to scan.
   * @returns The parsed number, or `NaN` if no prefix is valid. Overflow
   * can yield an infinity and underflow can yield signed zero.
   * @example `Number.parseFloat(" -1.25e2ms")` yields `-125`.
   * @see https://tc39.es/ecma262/2026/multipage/global-object.html#sec-parsefloat-string
   */
  static parseFloat(text: String): Number

  /**
   * Reads integer digits after leading whitespace and an optional sign.
   * Stops at the first digit or character outside the selected base.
   * @param text The string to scan. Letter digits are case-insensitive.
   * @param radix Converted to a signed 32-bit integer by truncating and
   * wrapping modulo `2 ** 32`, with nonfinite inputs treated as zero.
   * Omission or zero selects base 10 unless `0x` or `0X` follows the sign,
   * in which case base 16 is selected. Base 16 also accepts that prefix
   * when specified explicitly.
   * @returns The parsed number, preserving the sign of zero. Large values
   * can round or overflow. Bases other than `2`, `4`, `8`, `10`, `16`, and
   * `32` may approximate the integer, and decimal inputs may discard
   * precision beyond 20 significant digits. Returns `NaN` if no digits
   * are read or a nonzero converted radix is outside `2` through `36`.
   * @example `Number.parseInt(" -0x10")` yields `-16` and `Number.parseInt("101", 2)` yields `5`.
   * @see https://tc39.es/ecma262/2026/multipage/global-object.html#sec-parseint-string-radix
   */
  static parseInt(text: String, radix?: Number): Number

  /**
   * Formats a finite value with one leading digit and a signed `e` exponent.
   * When digits are specified, rounds to the nearest result, choosing the
   * larger magnitude on ties.
   * @param fractionDigits Digits after the decimal point, truncated toward
   * zero. `NaN` counts as zero. Omission or explicit `undefined` uses the
   * fewest digits needed to reproduce the original number.
   * @returns The exponential string. Nonfinite values use their ordinary
   * `toString()` spellings and bypass the digit range check.
   * @trap If the receiver is finite and the converted digit count is outside `0` through `100`.
   * @example `(125).toExponential(1)` yields `"1.3e+2"`.
   */
  toExponential(fractionDigits?: Number): String

  /**
   * Formats decimal fixed-point text and pads with trailing zeros to the
   * requested width. Rounds the stored value to the nearest result,
   * choosing the larger magnitude on ties.
   * @param fractionDigits Digits after the decimal point, truncated toward
   * zero. Omission and `NaN` use zero.
   * @returns Fixed-point text. Values with magnitude at least `1e21` and
   * nonfinite values use ordinary `toString()` formatting.
   * @trap If the converted digit count is outside `0` through `100`, including for nonfinite receivers.
   * @example `(1.25).toFixed(1)` yields `"1.3"` and `(1.25).toFixed(3)` yields `"1.250"`.
   */
  toFixed(fractionDigits?: Number): String

  /**
   * Formats this value with locale-dependent digits, separators, and rounding.
   * @param locales Requested locale identifiers in preference order. Omit for the runtime default.
   * @param options Formatting and rounding settings. Omit for decimal display.
   * @returns Display text, including locale-dependent forms for infinities and `NaN`.
   * @trap If a locale identifier is malformed or the options are invalid.
   * @example `(1234.5).toLocaleString("en-US")` may yield `"1,234.5"`.
   * @see https://tc39.es/ecma402/2026/#sec-number.prototype.tolocalestring
   */
  toLocaleString(locales?: Locales, options?: NumberFormatOptions): String

  /**
   * Rounds to a specified number of significant digits, choosing the
   * larger magnitude on ties. Uses exponential notation when the rounded
   * decimal exponent is below `-6` or at least `precision`.
   * @param precision Significant digits, truncated toward zero.
   * @returns The formatted string. Omission, explicit `undefined`, and
   * nonfinite receivers use ordinary `toString()` formatting.
   * @trap If a precision is supplied for a finite value and converts outside `1` through `100`.
   * `NaN` converts to zero and therefore traps for a finite receiver.
   * @example `(123.45).toPrecision(3)` yields `"123"` and `(123.45).toPrecision(2)` yields `"1.2e+2"`.
   */
  toPrecision(precision?: Number): String

  /**
   * Formats the number in a positional base with lowercase letter digits.
   * Base 10 uses exponential notation when the decimal exponent is below
   * `-6` or at least `21`.
   * @param radix The base, truncated toward zero, with omission and
   * explicit `undefined` selecting base 10.
   * @returns Text with enough digits to identify the numeric value. Both zeros
   * give `"0"`. Nonfinite values give `"NaN"`, `"Infinity"`, or `"-Infinity"`.
   * @trap If the converted base is outside `2` through `36`, including for nonfinite receivers.
   * @example `(255).toString(16)` yields `"ff"`.
   */
  toString(radix?: Number): String

  /** Returns the receiver unchanged, preserving signed zero, infinities, and `NaN`. */
  valueOf(): Number
}

/** Strings read in order from an array or an indexed source. */
type StringSegments = Union<ReadonlyArray<String>, IndexedArraySource<String>>

/** A Unicode locale identifier or an indexed list of identifiers in preference order. */
type Locales = Union<String, StringSegments>

/** Rounding rules for ties and for values between two increments. */
type NumberRoundingMode = Union<
  Union<Union<"ceil", "floor">, Union<"expand", "trunc">>,
  Union<Union<"halfCeil", "halfFloor">, Union<"halfExpand", Union<"halfTrunc", "halfEven">>>
>

/**
 * Locale and numeric display options shared by Number and BigInt.
 * Omitted fields use the ECMA-402 defaults for the requested format.
 * @see https://tc39.es/ecma402/2026/#sec-intl.numberformat
 */
export interface NumberFormatOptions {
  /** Uses lookup or implementation-defined best fit, the default. */
  readonly localeMatcher?: Union<"lookup", "best fit">

  /** Unicode numbering system identifier, overriding any `nu` locale extension. */
  readonly numberingSystem?: String

  /** Selects decimal, percentage, currency, or unit display. */
  readonly style?: Union<Union<"decimal", "percent">, Union<"currency", "unit">>

  /** Three-letter currency code. Required for currency display. */
  readonly currency?: String

  /** Displays the currency as its code, symbol, narrow symbol, or localized name. */
  readonly currencyDisplay?: Union<Union<"code", "symbol">, Union<"narrowSymbol", "name">>

  /** Uses standard or accounting conventions for currency signs. */
  readonly currencySign?: Union<"standard", "accounting">

  /** Sanctioned measure unit identifier. Required for unit display. */
  readonly unit?: String

  /** Selects the width of the localized unit label. */
  readonly unitDisplay?: Union<"short", Union<"narrow", "long">>

  /** Controls standard, scientific, engineering, or compact notation. */
  readonly notation?: Union<Union<"standard", "scientific">, Union<"engineering", "compact">>

  /** Selects a short or long magnitude label in compact notation. */
  readonly compactDisplay?: Union<"short", "long">

  /** Controls digit grouping. `false` disables grouping and `true` selects `"always"`. */
  readonly useGrouping?: Union<Boolean, Union<"auto", Union<"always", "min2">>>

  /** Controls when to display a sign. `"negative"` excludes negative zero. */
  readonly signDisplay?: Union<Union<"auto", "never">, Union<"always", Union<"exceptZero", "negative">>>

  /** Minimum integer digits, from 1 through 21. Smaller values are padded with zeros. */
  readonly minimumIntegerDigits?: Number

  /** Minimum fraction digits, from 0 through 100. Trailing zeros fill the minimum. */
  readonly minimumFractionDigits?: Number

  /** Maximum fraction digits, from 0 through 100. Values are rounded to this precision. */
  readonly maximumFractionDigits?: Number

  /** Minimum significant digits, from 1 through 21. */
  readonly minimumSignificantDigits?: Number

  /** Maximum significant digits, from 1 through 21. */
  readonly maximumSignificantDigits?: Number

  /**
   * Rounds to a multiple of the selected precision. Supported increments are
   * `1`, `2`, `5`, `10`, `20`, `25`, `50`, `100`, `200`, `250`, `500`,
   * `1000`, `2000`, `2500`, and `5000`. A value other than `1` requires
   * fraction-digit rounding and equal minimum and maximum fraction digits.
   */
  readonly roundingIncrement?: Number

  /** Resolves rounding direction and ties. The default is `"halfExpand"`. */
  readonly roundingMode?: NumberRoundingMode

  /** Chooses which of significant and fraction digit precision takes precedence. */
  readonly roundingPriority?: Union<"auto", Union<"morePrecision", "lessPrecision">>

  /** Controls whether a formatted integer keeps its fraction zeros. */
  readonly trailingZeroDisplay?: Union<"auto", "stripIfInteger">
}

/**
 * Locale resolution and collation options for `String.localeCompare`.
 * Omitted fields use ECMA-402 locale and collation defaults.
 * @see https://tc39.es/ecma402/2026/#sec-intl.collator
 */
export interface StringCollationOptions {
  /** Selects prefix lookup or implementation-defined best fit, which is the default. */
  readonly localeMatcher?: Union<"lookup", "best fit">

  /** Selects sorting (the default) or matching, for which only equality is useful. */
  readonly usage?: Union<"sort", "search">

  /**
   * Controls which differences are significant. `base` distinguishes base
   * letters, `accent` also distinguishes accents, `case` also distinguishes
   * case while ignoring accents, and `variant` distinguishes all of these
   * and possibly other differences. Sorting defaults to `variant`. Search
   * uses a locale-dependent default.
   */
  readonly sensitivity?: Union<"base", Union<"accent", Union<"case", "variant">>>

  /** Controls whether punctuation affects the comparison. The default depends on the locale. */
  readonly ignorePunctuation?: Boolean

  /**
   * Requests a Unicode collation type such as `phonebk`, overriding the
   * locale's `co` extension. Resolution falls back when the type is
   * unsupported. A malformed type traps when the options are used.
   */
  readonly collation?: String

  /** Compares digit sequences numerically when true. Overrides the locale's `kn` extension. */
  readonly numeric?: Boolean

  /** Sorts upper or lower case first, or uses the default case order with `"false"`. Overrides `kf`. */
  readonly caseFirst?: Union<"upper", Union<"lower", "false">>
}

/** Supplies the literal segments that `String.raw` interleaves with substitutions. */
export interface StringRawTemplate {
  /** Segments in source order, with one more segment than substitution for a complete template. */
  readonly raw: StringSegments
}

/** Computes literal replacement text for a string search. */
export interface StringReplacementCallback {
  /**
   * Runs synchronously for each selected occurrence.
   * @param matched The matched text.
   * @param offset The match's starting UTF-16 code-unit index.
   * @param input The entire original string.
   * @returns Text to insert verbatim.
   */
  (matched: String, offset: Number, input: String): String
}

/** A capture, offset, input, or named-capture table in a RegExp replacement callback's argument tail. */
export type RegExpReplacementArgument = Union<Optional<String>, Union<Number, RegExpGroups<String>>>

/** Computes literal replacement text for a regular-expression search. */
export interface RegExpReplacementCallback {
  /**
   * Runs synchronously for each selected match.
   * @param matched The entire matched substring.
   * @param argumentsAfterMatch Captures in group-number order, including
   * `undefined` for groups that did not participate, followed by the
   * starting UTF-16 code-unit index and the entire original string. The
   * final argument is the `groups` table when the pattern has named groups.
   * @returns Text to insert verbatim.
   */
  (matched: String, ...argumentsAfterMatch: RegExpReplacementArgument[]): String
}

/**
 * Immutable primitive UTF-16 text. A direct `text[index]` read returns one
 * code unit and traps unless the index is a nonnegative finite integer
 * within the string. Default iteration walks code points.
 *
 * Unless documented otherwise, methods truncate fractional positions
 * toward zero and treat `NaN` as zero.
 *
 * Call `String(value?)` to convert a value to text. Omission yields `""`
 * and explicit `undefined` yields `"undefined"`. Unsupported conversions trap.
 * @see https://tc39.es/ecma262/2026/multipage/text-processing.html#sec-string-objects
 */
export declare class String {
  private constructor()

  /** Number of UTF-16 code units. A supplementary code point contributes two units. */
  readonly length: Number

  /**
   * Exposes the underlying code units, including the individual halves of surrogate pairs.
   * @returns A sequence of numbers in `0x0000` through `0xFFFF` in source order.
   */
  codeUnits(): Iterable<Number>

  /**
   * Groups each surrogate pair into a single string and preserves any unpaired unit.
   * @returns The same sequence of strings as default string iteration.
   */
  codePoints(): Iterable<String>

  /**
   * Segments text into user-perceived characters.
   * @returns Grapheme-cluster substrings in source order, without normalization.
   * @example The base letter and combining accent in `"e\u0301"` form one cluster.
   * @see https://www.unicode.org/reports/tr29/
   */
  graphemes(): Iterable<String>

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
  at(index?: Number): Optional<String>

  /**
   * Reads one code unit as text.
   * @param index The position from the start. Defaults to zero.
   * @returns A one-code-unit string or `""` when the position is outside the string.
   */
  charAt(index?: Number): String

  /**
   * Reads the numeric value of one code unit.
   * @param index The position from the start. Defaults to zero.
   * @returns An integer in `0x0000` through `0xFFFF`, or `NaN` outside the string.
   */
  charCodeAt(index?: Number): Number

  /**
   * Decodes the code point beginning at a code-unit position. A trailing
   * surrogate at that position, or an unpaired leading surrogate, is
   * returned as its code-unit value.
   * @param index The position from the start. Defaults to zero.
   * @returns A numeric code point or `undefined` outside the string.
   * @example `"😀".codePointAt(0)` is `0x1F600` and `"😀".codePointAt(1)` is `0xDE00`.
   */
  codePointAt(index?: Number): Optional<Number>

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
  endsWith(searchString: String, endPosition?: Number): Boolean

  /**
   * Checks for a case-sensitive literal substring.
   * @param searchString The text to find. The empty string always matches.
   * @param position The earliest starting position, defaulting to zero and clamped to the string.
   * @returns Whether the substring occurs at or after that position.
   */
  includes(searchString: String, position?: Number): Boolean

  /**
   * Finds the first occurrence of a case-sensitive literal substring.
   * @param searchString The text to find. The empty string matches at the clamped starting position.
   * @param position The earliest starting position, defaulting to zero and clamped to the string.
   * @returns The starting code-unit index or `-1` when absent.
   */
  indexOf(searchString: String, position?: Number): Number

  /** Tests whether every surrogate is paired. The empty string is well formed. */
  isWellFormed(): Boolean

  /**
   * Finds the last occurrence of a case-sensitive literal substring.
   * @param searchString The text to find. The empty string matches at the clamped starting position.
   * @param position The latest permitted starting position. Omitted or
   * `NaN` starts at the end. Other positions are clamped to the string.
   * @returns The starting code-unit index or `-1` when absent.
   */
  lastIndexOf(searchString: String, position?: Number): Number

  /**
   * Compares text using locale-sensitive collation.
   * @param that The text to compare against.
   * @param locales Requested Unicode locale identifiers. Omission or an
   * empty list uses the runtime's default locale.
   * @param options Overrides for locale selection and collation.
   * @returns A negative number, zero, or a positive number according to
   * collation order. The magnitude of a nonzero result is implementation-defined.
   * @trap If a locale identifier or collation option is malformed.
   * @see https://tc39.es/ecma402/2026/#sec-string.prototype.localecompare
   */
  localeCompare(that: String, locales?: Locales, options?: StringCollationOptions): Number

  /**
   * Compiles a pattern with no flags and finds its first match.
   * @param pattern Regular-expression source, defaulting to the empty pattern.
   * @returns The full match and its captures, or `null` if there is no match.
   * @trap If `pattern` is invalid regular-expression source.
   */
  match(pattern?: String): Nullable<RegExpMatch>

  /**
   * Applies a regular expression to this string. A global expression starts
   * at zero and walks successive matches, advancing after empty matches.
   * Its `lastIndex` is reset to zero when the operation finishes. A
   * non-global expression follows the state rules of `RegExp.exec`.
   * @param pattern A RegExp or source text for a new expression with no flags.
   * Omission is equivalent to supplying empty source text.
   * @returns `null` when no match exists. A global match returns full-match
   * strings without capture metadata. A non-global match returns a `RegExpMatch`.
   * @trap If a string pattern is invalid.
   */
  match(pattern?: Union<String, RegExp>): Nullable<Union<Array<String>, RegExpMatch>>

  /**
   * Walks all matches and captures lazily. A supplied RegExp is copied with
   * its current `lastIndex`, leaving the original expression's state intact.
   * After an empty match the cursor advances by a code point in `u` or `v`
   * mode and a code unit otherwise.
   * @param pattern A global RegExp or source text compiled with `g`.
   * Omission uses the empty pattern.
   * @returns A single-pass synchronous cursor. An unmatched input yields no elements.
   * @trap If a supplied RegExp lacks `g` or the source text is invalid.
   * @example For `"aba"` and pattern `"a"`, the matches start at offsets `0` and `2`.
   */
  matchAll(pattern?: Union<String, RegExp>): IteratorObject<RegExpMatch>

  /**
   * Transforms text into a Unicode normalization form.
   * @param form `NFC` for canonical composition (the default), `NFD` for
   * canonical decomposition, or `NFKC`/`NFKD` for the compatibility forms.
   * @returns The normalized text.
   * @trap If `form` is outside those four case-sensitive names.
   * @example `"e\u0301".normalize("NFC")` produces `"\u00E9"`.
   */
  normalize(form?: String): String

  /**
   * Pads the end to a target length by repeating and truncating the filler
   * in code units. Truncation can split a surrogate pair.
   * @param targetLength Desired code-unit length, truncated and clamped to a nonnegative length.
   * @param padString The filler, defaulting to one space.
   * @returns The padded string, or the receiver's value if long enough or the filler is empty.
   * @trap If the resulting string exceeds the maximum supported length.
   */
  padEnd(targetLength: Number, padString?: String): String

  /**
   * Pads the start to a target length by repeating and truncating the filler
   * in code units. The receiver is preserved in full.
   * @param targetLength Desired code-unit length, truncated and clamped to a nonnegative length.
   * @param padString The filler, defaulting to one space.
   * @returns The padded string, or the receiver's value if long enough or the filler is empty.
   * @trap If the resulting string exceeds the maximum supported length.
   * @example `"7".padStart(4, "ab")` produces `"aba7"`.
   */
  padStart(targetLength: Number, padString?: String): String

  /**
   * Concatenates repeated copies of the receiver.
   * @param count The copy count, truncated toward zero, with `NaN` treated as zero.
   * @returns The repeated text, empty for a zero count or an empty receiver.
   * @trap If the converted count is negative or infinite, or the result is too long.
   */
  repeat(count: Number): String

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
  replace(searchValue: Union<String, RegExp>, replacement: String): String

  /**
   * Replaces the first literal occurrence with the result of a synchronous callback.
   * @param searchValue The literal substring. An empty string matches at the start.
   * @param replacer Receives the match, its code-unit offset, and the original
   * input. Its result is inserted verbatim.
   * @returns The substituted text. A missing occurrence leaves the text unchanged and skips the callback.
   */
  replace(searchValue: String, replacer: StringReplacementCallback): String

  /**
   * Replaces RegExp matches with callback results. Global expressions
   * collect matches from zero before invoking callbacks in match order.
   * Non-global expressions select one match under the rules of `RegExp.exec`.
   * @param searchValue The regular expression.
   * @param replacer Receives match text, captures, offset, input and any
   * named-capture table. Its result is inserted verbatim.
   * @returns The substituted text. A missing match leaves the text unchanged and skips the callback.
   */
  replace(searchValue: RegExp, replacer: RegExpReplacementCallback): String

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
  replaceAll(searchValue: Union<String, RegExp>, replacement: String): String

  /**
   * Replaces all non-overlapping literal occurrences with callback results.
   * @param searchValue The literal substring. An empty string matches at every code-unit boundary.
   * @param replacer Runs synchronously in match order. Each result is inserted verbatim.
   * @returns The substituted text or the receiver's value when no match exists.
   */
  replaceAll(searchValue: String, replacer: StringReplacementCallback): String

  /**
   * Replaces all matches of a global expression with callback results.
   * Matches are collected from zero and `lastIndex` is reset before any callback runs.
   * @param searchValue The global regular expression.
   * @param replacer Runs synchronously in match order. Each result is inserted verbatim.
   * @returns The substituted text or the receiver's value when no match exists.
   * @trap If `searchValue` lacks `g`.
   */
  replaceAll(searchValue: RegExp, replacer: RegExpReplacementCallback): String

  /**
   * Finds the starting index of a regular-expression match. Matching
   * starts at zero and preserves the supplied expression's `lastIndex`.
   * @param pattern A RegExp or source text compiled with no flags. Omission uses the empty pattern.
   * @returns The first match's code-unit index or `-1` when there is no match.
   * @trap If a string pattern is invalid.
   */
  search(pattern?: Union<String, RegExp>): Number

  /**
   * Extracts a half-open range of code units. Negative bounds count back
   * from the end. The resolved bounds are clamped to the string.
   * @param start The starting position, defaulting to zero.
   * @param end The exclusive end, defaulting to the string's length.
   * @returns The selected text, empty if end is at or before start.
   * @example `"abc".slice(-2)` produces `"bc"`.
   */
  slice(start?: Number, end?: Number): String

  /**
   * Splits at literal separator occurrences and discards the separators.
   * @param separator The literal separator. Omission preserves the string
   * as one item. An empty separator returns individual code units and
   * produces an empty array for an empty receiver.
   * @param limit The maximum result length, converted to an unsigned
   * 32-bit integer when supplied. Zero returns an empty array.
   * @returns A new array of the resulting segments in order.
   * @example `",a,".split(",")` produces `["", "a", ""]`.
   */
  split(separator?: String, limit?: Number): Array<String>

  /**
   * Splits at RegExp matches or literal separator occurrences. RegExp
   * captures are inserted in order after each accepted split, including
   * `undefined` for an unmatched group. Empty RegExp matches at the input
   * edges or at an already-used boundary do not split the text. The
   * original RegExp is left intact.
   * @param separator A regular expression or a literal separator. Omission returns the entire string as one item.
   * @param limit The maximum result length, including captures. A supplied
   * limit is converted to an unsigned 32-bit integer and zero returns an empty array.
   * @returns A new array of segments and any captured values.
   * @example `"a1b".split(new RegExp("(\\d)"))` produces `["a", "1", "b"]`.
   */
  split(separator?: Union<String, RegExp>, limit?: Number): Array<Optional<String>>

  /**
   * Checks for a prefix at the given position.
   * @param searchString The literal text to compare. The empty string always matches.
   * @param position The starting position, defaulting to zero and clamped to the string.
   * @returns Whether the case-sensitive prefix matches exactly.
   */
  startsWith(searchString: String, position?: Number): Boolean

  /**
   * Extracts a half-open range using bounds clamped to the string. Bounds
   * are exchanged if the clamped start is greater than the clamped end.
   * @param start The starting position, defaulting to zero.
   * @param end The exclusive end, defaulting to the string's length.
   * @returns The selected code units, empty when the bounds coincide.
   * @example `"abc".substring(2, 1)` produces `"b"`.
   */
  substring(start?: Number, end?: Number): String

  /**
   * Applies locale-sensitive lowercase mapping. Mapping may change the length.
   * @param locales Uses the first requested locale, or the runtime default
   * when omitted or empty. An unsupported locale falls back to default Unicode casing.
   * @returns The lowercased text.
   * @trap If a locale identifier is malformed.
   * @example `"I".toLocaleLowerCase("tr")` produces `"\u0131"`.
   */
  toLocaleLowerCase(locales?: Locales): String

  /**
   * Applies locale-sensitive uppercase mapping. Mapping may change the length.
   * @param locales Uses the first requested locale, or the runtime default
   * when omitted or empty. An unsupported locale falls back to default Unicode casing.
   * @returns The uppercased text.
   * @trap If a locale identifier is malformed.
   * @example `"i".toLocaleUpperCase("tr")` produces `"\u0130"`.
   */
  toLocaleUpperCase(locales?: Locales): String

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

  /** Returns this primitive string value unchanged. */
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

  /** Returns this primitive string value unchanged. */
  valueOf(): String

  /**
   * Builds a string from UTF-16 code units. Inputs are truncated toward
   * zero and reduced modulo `65536`. Nonfinite inputs become zero.
   * @param codeUnits The units in output order.
   * @returns The combined units, possibly containing lone surrogates. With no arguments returns `""`.
   * @example `String.fromCharCode(0xD83D, 0xDE00)` produces `"😀"`.
   */
  static fromCharCode(...codeUnits: Number[]): String

  /**
   * Builds a string from Unicode code points. A supplementary code point
   * becomes a surrogate pair. A surrogate value is emitted as one code unit.
   * @param codePoints Integers from `0` through `0x10FFFF` in output order.
   * @returns The encoded text, empty when called without arguments.
   * @trap If any code point is nonfinite, fractional, or outside that range.
   * @example `String.fromCodePoint(0x1F600)` produces `"😀"`.
   */
  static fromCodePoint(...codePoints: Number[]): String

  /**
   * Interleaves raw segments with converted substitutions, preserving the
   * actual code units in each segment, including backslashes.
   * @param template The raw segments in output order.
   * @param substitutions Values inserted between successive segments.
   * Missing values contribute empty strings and extra values are ignored.
   * @returns The joined text, or `""` when there are no raw segments.
   * @trap If a required substitution cannot be converted to text.
   */
  static raw(template: StringRawTemplate, ...substitutions: unknown[]): String
}

/** The primitive boolean type. Call `Boolean(value?)` for an explicit conversion. */
export declare class Boolean {
  /** Blocks construction with `new` and keeps boolean values primitive. */
  private constructor()

  /**
   * Returns this primitive boolean value unchanged.
   * @returns The receiver without converting it to text.
   */
  valueOf(): Boolean

  /**
   * Formats this primitive boolean value as text.
   * @returns `"true"` or `"false"`.
   * @example `true.toString()` produces `"true"`.
   */
  toString(): String
}

/** The primitive arbitrary-precision integer type. Call `BigInt(value)` for a conversion. */
export declare class BigInt {
  /** Blocks construction with `new` and keeps integer values primitive. */
  private constructor()

  /**
   * Wraps an integer to a signed `bits`-wide two's-complement value.
   * The result keeps the sign selected by the highest retained bit.
   * @param bits The width, truncated toward zero. `NaN` is treated as zero.
   * @param value The integer whose low bits are retained.
   * @returns A signed integer in the range for `bits` bits, or `0n` for zero width.
   * @trap If the width after truncation is outside `0` through `Number.MAX_SAFE_INTEGER`,
   * or the result cannot be represented within available memory.
   * @example `BigInt.asIntN(8, 255n)` produces `-1n`.
   */
  static asIntN(bits: Number, value: BigInt): BigInt

  /**
   * Wraps an integer to an unsigned `bits`-wide value by retaining low bits.
   * @param bits The width, truncated toward zero. `NaN` is treated as zero.
   * @param value The integer whose low bits are retained.
   * @returns A nonnegative integer in the range for `bits` bits, or `0n` for zero width.
   * @trap If the width after truncation is outside `0` through `Number.MAX_SAFE_INTEGER`,
   * or the result cannot be represented within available memory.
   * @example `BigInt.asUintN(8, -1n)` produces `255n`.
   */
  static asUintN(bits: Number, value: BigInt): BigInt

  /**
   * Formats the integer directly with locale-dependent digits, separators, and rounding.
   * @param locales Requested locale identifiers in preference order. Omit for the runtime default.
   * @param options Formatting and rounding settings. Omit for decimal display.
   * @returns Display text without converting the integer to Number.
   * @trap If a locale identifier is malformed or the options are invalid.
   * @example `(1234n).toLocaleString("en-US")` may yield `"1,234"`.
   * @see https://tc39.es/ecma402/2026/#sec-bigint.prototype.tolocalestring
   */
  toLocaleString(locales?: Locales, options?: NumberFormatOptions): String

  /**
   * Formats the integer in a positional base with lowercase letter digits.
   * @param radix The base, truncated toward zero, with omission and
   * explicit `undefined` selecting base 10.
   * @returns The signed integer text without a decimal point.
   * @trap If the converted base is outside `2` through `36`.
   * @example `(255n).toString(16)` produces `"ff"`.
   */
  toString(radix?: Number): String

  /**
   * Returns this primitive integer value unchanged.
   * @returns The receiver without converting it to Number.
   */
  valueOf(): BigInt
}

/** The primitive unique identity type. Call `Symbol(description?)` to create an identity. */
export declare class Symbol {
  /** Blocks construction with `new`. Create identities by calling `Symbol()`. */
  private constructor()

  /** Well-known identity for obtaining an asynchronous iterator. */
  static readonly asyncIterator: Symbol

  /** Well-known identity for the ECMAScript instance-test protocol. */
  static readonly hasInstance: Symbol

  /** Well-known identity for opting into or out of concatenation spreading. */
  static readonly isConcatSpreadable: Symbol

  /** Well-known identity for obtaining a synchronous iterator. */
  static readonly iterator: Symbol

  /** Well-known identity for finding matches in a string. */
  static readonly match: Symbol

  /** Well-known identity for iterating all matches in a string. */
  static readonly matchAll: Symbol

  /** Well-known identity for replacing matches in a string. */
  static readonly replace: Symbol

  /** Well-known identity for locating a match in a string. */
  static readonly search: Symbol

  /** Well-known identity for selecting a derived object's constructor. */
  static readonly species: Symbol

  /** Well-known identity for splitting a string at matches. */
  static readonly split: Symbol

  /** Well-known identity for an object's conversion to a primitive. */
  static readonly toPrimitive: Symbol

  /** Well-known identity for an object's descriptive type tag. */
  static readonly toStringTag: Symbol

  /** Well-known identity for ECMAScript object-scope exclusions. */
  static readonly unscopables: Symbol

  /**
   * The text supplied when the identity was created. A missing description
   * produces `undefined`, which is distinct from an empty string.
   */
  readonly description: Optional<String>

  /**
   * Returns the identity stored in the runtime instance's symbol registry for a key.
   * Repeated calls with equal keys return the same identity.
   * @param key The exact registry key, including an empty string.
   * @returns The registered identity, creating it on first use.
   */
  static for(key: String): Symbol

  /**
   * Finds the registry key associated with a registered identity.
   * @param symbol The identity to inspect.
   * @returns The original registry key, or `undefined` when the identity was not registered.
   */
  static keyFor(symbol: Symbol): Optional<String>

  /**
   * Formats the identity description without consulting the registry.
   * @returns `Symbol(description)`. Missing and empty descriptions both format as `Symbol()`.
   */
  toString(): String

  /**
   * Returns this unique identity unchanged.
   * @returns The receiver, preserving identity equality.
   */
  valueOf(): Symbol
}

/** The common object type. `is` performs identity/SameValue comparison. */
export declare class Object {
  /**
   * Compares values using built-in equality without calling `Equatable`.
   * @param a First value to compare.
   * @param b Second value to compare.
   * @returns Whether the operands are the same value or share reference identity.
   * Numeric `NaN` compares equal to itself, and positive and negative zero differ.
   */
  static is(a: unknown, b: unknown): Boolean
}

/**
 * Object describing a failure. Pass it to `Promise.reject` to report a
 * recoverable failure. Unrecoverable runtime faults terminate the runtime
 * instance through a Trap.
 * @see https://tc39.es/ecma262/2026/multipage/fundamental-objects.html#sec-error-objects
 */
export declare class Error {
  /** Display name, initially the name of the built-in error class. */
  name: String

  /** Human-readable description, initially empty when no message is given. */
  message: String

  /** Underlying value supplied at construction, initially `undefined` when omitted. */
  cause?: unknown

  /**
   * Creates an error value.
   * @param message Human-readable description. Omit for an empty string.
   * @param cause Underlying value, passed directly and stored unchanged.
   * @example `new Error("Could not load settings", new SyntaxError("Invalid JSON"))`
   * preserves the original parsing failure as `cause`.
   */
  constructor(message?: String, cause?: unknown)

  /**
   * Tests whether a value is an instance of `Error` or a subclass.
   * @param value The value to test.
   * @returns `true` for error instances and `false` for other values.
   */
  static isError(value: unknown): Boolean

  /**
   * Formats the current name and message. An empty component is omitted.
   * @returns The nonempty component, an empty string if both are empty,
   * or the name followed by `": "` and the message if both are nonempty.
   * @example `new RangeError("Invalid size").toString()` gives `"RangeError: Invalid size"`.
   */
  toString(): String
}

/** Compatibility type for a failure explicitly reported by an evaluator. */
export declare class EvalError extends Error {
  /**
   * Creates an evaluation error value.
   * @param message Evaluation failure details. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/**
 * Describes a recoverable failure caused by a value outside an accepted range.
 * Direct out-of-bounds indexing traps.
 */
export declare class RangeError extends Error {
  /**
   * Creates a range error value.
   * @param message Description of the invalid value or allowed range. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/**
 * Describes a recoverable failure to resolve a reference, such as a missing
 * name in application data. Reading an uninitialized TSP binding traps.
 */
export declare class ReferenceError extends Error {
  /**
   * Creates a reference error value.
   * @param message Details about the unresolved reference. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/** Describes a recoverable parsing failure, such as malformed JSON input. */
export declare class SyntaxError extends Error {
  /**
   * Creates a syntax error value.
   * @param message Details about the invalid syntax. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/**
 * Describes a recoverable operation failure caused by an incompatible value
 * type. A failed dynamic `as` check traps.
 */
export declare class TypeError extends Error {
  /**
   * Creates a type error value.
   * @param message Details about the incompatible value. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/** Describes a URI encoding or decoding failure, such as a malformed percent escape. */
export declare class URIError extends Error {
  /**
   * Creates a URI error value.
   * @param message Details about the invalid URI input. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/**
 * Reports a dynamic import failure while loading or linking a module or
 * resolving a runtime dependency. Initialization rejections retain their
 * original error types.
 */
export declare class ModuleLoadError extends Error {
  /**
   * Creates a module load error value.
   * @param message Details about the failed import. Omit for an empty string.
   * @param cause Underlying value, stored unchanged.
   */
  constructor(message?: String, cause?: unknown)
}

/**
 * Combines an `await using` release rejection with the rejection already
 * pending. Resources are released in reverse acquisition order. Each
 * subsequent release rejection wraps the pending rejection again.
 * @typeParam E The newest release error type.
 * @typeParam S The type of the pending rejection being wrapped.
 */
export declare class SuppressedError<E extends Error = Error, S extends Error = Error> extends Error {
  /** The newest resource-release failure. */
  readonly error: E

  /** The previously pending rejection, which may itself be a `SuppressedError`. */
  readonly suppressed: S

  /**
   * Preserves both rejection reasons by reference.
   * @param error The newest resource-release rejection.
   * @param suppressed The rejection already pending when the release failed.
   */
  constructor(error: E, suppressed: S)
}

/**
 * Collects related failures in one error value. When all inputs reject,
 * `Promise.any` reports an aggregate with reasons in input order.
 */
export declare class AggregateError extends Error {
  /**
   * A shallow snapshot of the source in iteration order. Duplicate entries
   * are preserved, and each error retains its identity.
   */
  errors: Array<Error>

  /**
   * Consumes a synchronous source immediately. An empty source produces an
   * empty array. The iterator's completion value is discarded.
   * @typeParam R Iterator completion type. Defaults to `void`.
   * @param errors An array view or synchronous iterable of errors.
   * @param message Description of the group. Omit for an empty string.
   * @param cause Underlying value for the group, stored unchanged.
   * @trap If the source yields more entries than an array can hold.
   * @example `new AggregateError([firstError, secondError], "Both attempts failed")`
   * retains the two errors in the order given.
   */
  constructor<R = void>(
    errors: Union<ReadonlyArray<Error>, Iterable<Error, R>>,
    message?: String,
    cause?: unknown,
  )
}

/**
 * Readable table of the named groups in a regular-expression match.
 * `get(name)` yields `undefined` for an unknown name or a group that did
 * not participate. A matched empty group has a value.
 * @typeParam Capture `String` for matched text or `RegExpMatchRange` for indices.
 */
export interface RegExpGroups<Capture> extends IndexReadable<String, Optional<Capture>> {}

/**
 * Half-open UTF-16 code-unit range in the original input. `start` is
 * inclusive and `end` is exclusive. The positions coincide for an empty match.
 */
export type RegExpMatchRange = [start: Number, end: Number]

/**
 * The ranges produced for a successful match of an expression with `d`.
 * Entry zero covers the entire match. Later entries follow capture-number
 * order. An unmatched capture has an `undefined` entry.
 */
export declare class RegExpMatchIndices extends Array<Optional<RegExpMatchRange>> {
  /** Allocated by the matching operation when the pattern requests indices. */
  private constructor()

  /**
   * Reads or replaces a range by capture number.
   * @param index Capture number. Access outside the array bounds traps.
   */
  [index: Number]: Optional<RegExpMatchRange>

  /** The ranges keyed by group name, or `undefined` when there are no named groups. */
  groups: Optional<RegExpGroups<RegExpMatchRange>>
}

/**
 * Captures and metadata for one successful regular-expression match.
 * Initially entry zero holds the entire matched substring. Capture `n`
 * is at index `n` and is `undefined` if it did not participate. A group
 * that matches without consuming input contributes an empty string.
 */
export declare class RegExpMatch extends Array<Optional<String>> {
  /** Allocated by `RegExp.exec`, non-global `String.match`, or each step of `String.matchAll`. */
  private constructor()

  /**
   * Reads or replaces captured text by capture number.
   * @param index Capture number. Access outside the array bounds traps.
   */
  [index: Number]: Optional<String>

  /** Zero-based UTF-16 code-unit position where the entire match starts. */
  index: Number

  /** The complete original input string. */
  input: String

  /** Captured text keyed by group name, or `undefined` when there are no named groups. */
  groups: Optional<RegExpGroups<String>>

  /** The matching code-unit ranges when `d` is set, otherwise `undefined`. */
  indices: Optional<RegExpMatchIndices>
}

/**
 * A compiled ECMAScript regular expression. The source and flags remain
 * fixed after construction. Global and sticky expressions keep a mutable
 * UTF-16 code-unit cursor in `lastIndex`.
 * @see https://tc39.es/ecma262/2026/multipage/text-processing.html#sec-regexp-regular-expression-objects
 */
export declare class RegExp {
  /**
   * Compiles a pattern or creates a fresh copy of a compiled expression.
   * The new expression starts with `lastIndex` zero.
   * @param pattern Source text or an expression whose source is copied.
   * Omission compiles the empty pattern. Escape backslashes in string literals.
   * @param flags A sequence of `d`, `g`, `i`, `m`, `s`, `u`, `v`, and `y`.
   * Omit it to inherit the supplied expression's flags or to use no flags
   * for source text. Pass `""` to clear inherited flags.
   * @trap If the pattern is invalid for the flags, any flag is unknown or
   * repeated, or both `u` and `v` are supplied.
   * @example `new RegExp("\\d+", "g")` compiles a global match for runs of digits.
   */
  constructor(pattern?: Union<String, RegExp>, flags?: String)

  /**
   * Produces pattern text that matches the input literally. Characters
   * requiring escaping include syntax characters, certain punctuators,
   * whitespace and lone surrogates. A leading ASCII letter or digit is
   * escaped to avoid extending a preceding escape when concatenated.
   * @param text Literal text to embed in a regular-expression pattern.
   * @returns The escaped pattern fragment.
   * @example `new RegExp("^" + RegExp.escape("a.b") + "$").test("a.b")` is `true`.
   */
  static escape(text: String): String

  /** Whether `s` allows the dot atom to match line terminators. */
  readonly dotAll: Boolean

  /** Enabled flags in `dgimsuvy` order, or `""` when none are enabled. */
  readonly flags: String

  /** Whether `g` makes repeated matching use and update `lastIndex`. */
  readonly global: Boolean

  /** Whether `d` adds code-unit ranges to each match result's `indices`. */
  readonly hasIndices: Boolean

  /** Whether `i` enables case-insensitive matching under the chosen Unicode mode. */
  readonly ignoreCase: Boolean

  /**
   * Cursor used by `exec` and `test` in `g` or `y` mode. Assign a code-unit
   * offset to start there. Matching applies nonnegative length conversion,
   * truncating fractions and treating negative or `NaN` values as zero.
   * Success stores the exclusive end of the match. Failure resets the
   * cursor to zero. Other expressions leave this property intact.
   */
  lastIndex: Number

  /** Whether `m` allows `^` and `$` to match at line boundaries inside the input. */
  readonly multiline: Boolean

  /** Pattern text, escaped as needed for a regular-expression literal. Empty patterns produce `(?:)`. */
  readonly source: String

  /** Whether `y` requires a match at `lastIndex` without searching later positions. */
  readonly sticky: Boolean

  /** Whether the `u` Unicode flag is set, enabling code-point matching and Unicode syntax. */
  readonly unicode: Boolean

  /** Whether the `v` flag enables Unicode matching with extended character-set syntax. */
  readonly unicodeSets: Boolean

  /**
   * Finds one match and builds its capture array. With `g` or `y`, starts at
   * the converted `lastIndex` and updates it to the match end, or resets it
   * to zero on failure. An empty match leaves the cursor at that empty
   * span. Without those flags the search starts at zero.
   * @param string The complete input text.
   * @returns The match with its capture metadata, or `null` when there is no match.
   * @example `new RegExp("(a)?b", "d").exec("b")` has `"b"` at index zero
   * and `undefined` for capture one and its range.
   */
  exec(string: String): Nullable<RegExpMatch>

  /**
   * Checks whether matching succeeds. It follows the same `lastIndex`
   * rules as `exec`, including for empty matches and failures.
   * @param string The complete input text.
   * @returns `true` when a match exists.
   */
  test(string: String): Boolean

  /** Returns a literal-style representation containing `/`, `source`, `/`, and `flags`, in that order. */
  toString(): String
}

/**
 * Weak reference to an object with reference identity. The referent may be
 * collected, in which case `deref` returns `undefined`. Creating a weak
 * reference alone does not keep the referent alive. Collection timing is unspecified.
 * @typeParam T The referent type. It must be an object with reference identity.
 */
export declare class WeakRef<T extends Object> {
  /**
   * Creates a weak reference to `target`.
   * @param target Object to reference weakly.
   */
  constructor(target: T)

  /**
   * Reads the current referent.
   * @returns The referent if it has yet to be collected, or `undefined` after collection.
   */
  deref(): Optional<T>
}

/**
 * Admits a value of either alternative directly, preserving its runtime representation.
 * @typeParam A The first alternative.
 * @typeParam B The second alternative.
 */
export enum Union<A, B> {
  /** The `A` alternative of the transparent union. */
  A,
  /** The `B` alternative of the transparent union. */
  B,
}

/**
 * Requires a value to satisfy both type contracts.
 * @typeParam A The first intersected type.
 * @typeParam B The second intersected type.
 */
@Transparent
export interface Intersection<A, B> extends A, B {}

/**
 * Transparent union of `T` and `undefined`.
 * @typeParam T The value type before adding `undefined`.
 */
export enum Optional<T> {
  /** Keeps the value of `T`. */
  T,
  /** Represents an omitted or explicitly undefined value. */
  Undefined,
}

/**
 * Transparent union of `T` and `null`.
 * @typeParam T The value type before adding `null`.
 */
export enum Nullable<T> {
  /** Keeps the value of `T`. */
  T,
  /** Represents `null`. */
  Null,
}

/**
 * Transparent union of `T`, `null`, and `undefined`.
 * @typeParam T The value type before adding `null` and `undefined`.
 */
export enum Nullish<T> {
  /** Keeps the value of `T`. */
  T,
  /** Represents `null`. */
  Null,
  /** Represents an omitted or explicitly undefined value. */
  Undefined,
}

/**
 * Shape of a constructible value producing `T` from arguments `A`.
 * @typeParam T The constructed instance type.
 * @typeParam A The constructor argument tuple.
 * @remarks v0.1.59 defers the overload-extraction rules for this construct
 * signature utility.
 */
export type Constructor<T, A extends unknown[] = unknown[]> = T

/**
 * Instance type produced by a constructor type.
 * @typeParam T The constructor type to inspect.
 * @remarks v0.1.59 defers the overload-extraction rules for this construct
 * signature utility.
 */
export type InstanceType<T> = T

/**
 * Argument tuple accepted by a constructor type.
 * @typeParam T The constructor type to inspect.
 * @remarks v0.1.59 defers the overload-extraction rules for this construct
 * signature utility.
 */
export type ConstructorParameters<T> = T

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
   * the remaining resources are still released. A new rejection wraps an
   * already pending rejection in a `SuppressedError`.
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
   * @returns The numeric hash code.
   */
  hashCode(): Number
}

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

/** Logical NOT protocol for `!a`. */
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

/** Declaration kinds that may carry a runtime annotation. */
export enum AnnotationTarget {
  /** Allows the annotation on a class declaration. */
  ClassDeclaration,
  /** Allows the annotation on a class method declaration. */
  ClassMethodDeclaration,
  /** Allows the annotation on a parameter of a class method. */
  ClassMethodParameterDeclaration,
  /** Allows the annotation on a class getter declaration. */
  ClassGetterDeclaration,
  /** Allows the annotation on a class setter declaration. */
  ClassSetterDeclaration,
  /** Allows the annotation on a class field declaration. */
  ClassFieldDeclaration,
  /** Allows the annotation on an interface declaration. */
  InterfaceDeclaration,
  /** Allows the annotation on an interface method declaration. */
  InterfaceMethodDeclaration,
  /** Allows the annotation on a parameter of an interface method. */
  InterfaceMethodParameterDeclaration,
  /** Allows the annotation on an interface getter declaration. */
  InterfaceGetterDeclaration,
  /** Allows the annotation on an interface setter declaration. */
  InterfaceSetterDeclaration,
  /** Allows the annotation on an interface field declaration. */
  InterfaceFieldDeclaration,
  /** Allows the annotation on an enum declaration. */
  EnumDeclaration,
  /** Allows the annotation on a function declaration. */
  FunctionDeclaration,
  /** Allows the annotation on a parameter of a function declaration. */
  FunctionParameterDeclaration,
}

/** Whether an annotation is retained in source, binary metadata, or at runtime. */
export enum RetentionPolicy {
  /** Retains the annotation only in source text. */
  Source = "source",
  /** Retains the annotation in compiled binary metadata. */
  Binary = "binary",
  /** Retains the annotation for runtime reflection. */
  Runtime = "runtime",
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
 * An annotation without this setting uses `RetentionPolicy.Source`.
 */
export annotation Retention {
  /**
   * Selects one retention policy. Each annotation declaration accepts one
   * application of `Retention`.
   * @param policy Lifetime of the annotation metadata.
   */
  constructor(policy: RetentionPolicy)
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

/** Phase in which an evaluation annotation is valid. */
export enum EvaluationTarget {
  /** Evaluates the annotated declaration or static import at compile time. */
  CompileTime = "compile-time",
  /** Activates the annotated declaration or static import in the runtime target. */
  Runtime = "runtime",
}

/** Platforms recognized by built-in conditional macros. */
export enum PlatformTarget {
  /** The Microsoft Windows platform. */
  Windows = "windows",
  /** The Apple macOS platform. */
  MacOS = "macos",
  /** The Linux platform. */
  Linux = "linux",
  /** The Android platform. */
  Android = "android",
  /** The Apple iOS platform. */
  IOS = "ios",
  /** The HarmonyOS platform. */
  HarmonyOS = "harmonyos",
  /** The OpenHarmony platform. */
  OpenHarmony = "openharmony",
  /** The FreeBSD platform. */
  FreeBSD = "freebsd",
}

/** Architectures recognized by built-in conditional macros. */
export enum ArchitectureTarget {
  /** The 64-bit x86 (x86-64) architecture. */
  X64 = "x64",
  /** The 64-bit ARM (AArch64) architecture. */
  ARM64 = "arm64",
  /** The 32-bit x86 architecture. */
  X86 = "x86",
  /** The 32-bit ARM architecture. */
  ARM = "arm",
  /** The 64-bit RISC-V architecture. */
  RISCV64 = "riscv64",
  /** The 32-bit WebAssembly target. */
  WASM32 = "wasm32",
  /** The 64-bit WebAssembly target. */
  WASM64 = "wasm64",
}

/**
 * Makes an empty interface a transparent intersection of its base types.
 * The interface introduces no nominal identity or default methods.
 *
 * @param declaration Interface supplied by the compiler at the annotation site.
 * @returns The interface whose bases supply its type and members.
 */
export macro Transparent(declaration: InterfaceDeclaration): InterfaceDeclaration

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

/** Result of a relational comparison, including unordered operands. */
export enum Ordering {
  /** The left operand sorts before the right operand. */
  Less = 0,
  /** The operands have equal rank. */
  Equal = 1,
  /** The left operand sorts after the right operand. */
  Greater = 2,
  /** The operands are not ordered relative to each other. */
  Unordered = 3,
}
