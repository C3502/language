/**
 * Date and time standard library module (`std/time`).
 *
 * `Date` is an immutable instant stored as whole milliseconds since the Unix
 * epoch. Derivation returns a new `Date` instead of mutating the receiver.
 * Recoverable calendar validation failures reject with `Error`.
 */

import type { Error } from "std"
import type { Promise } from "std/async"
import type { Comparable, Equatable, Ordering } from "std/operator"
import type { Hashable } from "std/types"

/**
 * Calendar month numbered from `1` for January through `12` for December.
 */
export enum Month {
  /**
   * The first month of the year.
   */
  January = 1,
  /**
   * The second month of the year.
   */
  February = 2,
  /**
   * The third month of the year.
   */
  March = 3,
  /**
   * The fourth month of the year.
   */
  April = 4,
  /**
   * The fifth month of the year.
   */
  May = 5,
  /**
   * The sixth month of the year.
   */
  June = 6,
  /**
   * The seventh month of the year.
   */
  July = 7,
  /**
   * The eighth month of the year.
   */
  August = 8,
  /**
   * The ninth month of the year.
   */
  September = 9,
  /**
   * The tenth month of the year.
   */
  October = 10,
  /**
   * The eleventh month of the year.
   */
  November = 11,
  /**
   * The twelfth month of the year.
   */
  December = 12,
}

/**
 * Day of the week numbered from `1` for Monday through `7` for Sunday.
 */
export enum Weekday {
  /**
   * The first day of the ISO week.
   */
  Monday = 1,
  /**
   * The second day of the ISO week.
   */
  Tuesday = 2,
  /**
   * The third day of the ISO week.
   */
  Wednesday = 3,
  /**
   * The fourth day of the ISO week.
   */
  Thursday = 4,
  /**
   * The fifth day of the ISO week.
   */
  Friday = 5,
  /**
   * The sixth day of the ISO week.
   */
  Saturday = 6,
  /**
   * The seventh and final day of the ISO week.
   */
  Sunday = 7,
}

/**
 * An immutable instant with millisecond precision. Instances are created with
 * the static factories and never change after construction. Local-time
 * accessors interpret the instant in the host time zone; UTC accessors and
 * conversions are independent of the host time zone.
 */
export class Date implements Equatable<Date>, Comparable<Date>, Hashable {
  /**
   * Dates are created through the static factories and derivation methods.
   */
  private constructor()

  /**
   * Creates a date from the host's current local wall-clock time.
   * @returns The current instant.
   */
  static now(): Date

  /**
   * Creates a date from the host's current UTC clock.
   * @returns The current instant.
   */
  static utc(): Date

  /**
   * Reads the host's current UTC clock as epoch milliseconds.
   * @returns The current UTC timestamp in milliseconds since `1970-01-01T00:00:00Z`.
   */
  static timestamp(): Int

  /**
   * Creates a date from a UTC epoch timestamp.
   * @param milliseconds Milliseconds since `1970-01-01T00:00:00Z`, which may
   * be negative for instants before the epoch.
   * @returns The corresponding immutable date.
   */
  static fromTimestamp(milliseconds: Int): Date

  /**
   * Parses an ISO 8601 date-time string.
   * @param text The ISO 8601 text to parse.
   * @returns A promise fulfilled with the parsed date, or rejected with
   * `Error` when the text is not a valid ISO 8601 date-time.
   * @example `await Date.parse("2024-02-29T12:00:00.000Z")`
   */
  static parse(text: String): Promise<Date, Error>

  /**
   * Creates a date from validated calendar components.
   * @param year The full proleptic Gregorian year.
   * @param month The calendar month.
   * @param day The one-based day of the month.
   * @param hour The hour on a 24-hour clock, defaulting to `0`.
   * @param minute The minute within the hour, defaulting to `0`.
   * @param second The second within the minute, defaulting to `0`.
   * @param millisecond The millisecond within the second, defaulting to `0`.
   * @param offsetMinutes The offset from UTC in minutes, defaulting to the host
   * time zone when omitted. Positive values denote zones ahead of UTC.
   * @returns A promise fulfilled with the created date, or rejected with
   * `Error` when any component is outside its legal range or the calendar date
   * does not exist.
   */
  static create(
    year: Int,
    month: Month,
    day: Int,
    hour?: Int,
    minute?: Int,
    second?: Int,
    millisecond?: Int,
    offsetMinutes?: Int,
  ): Promise<Date, Error>

  /**
   * Returns the UTC epoch timestamp of this instant.
   * @returns Milliseconds since `1970-01-01T00:00:00Z`.
   */
  getTimestamp(): Int

  /**
   * Returns the year in the host time zone.
   * @returns The full proleptic Gregorian year.
   */
  getYear(): Int

  /**
   * Returns the month in the host time zone.
   * @returns The calendar month.
   */
  getMonth(): Month

  /**
   * Returns the one-based day of the month in the host time zone.
   * @returns A day from `1` through `31`.
   */
  getDay(): Int

  /**
   * Returns the day of the week in the host time zone.
   * @returns The ISO weekday.
   */
  getWeekday(): Weekday

  /**
   * Returns the hour in the host time zone.
   * @returns An hour from `0` through `23`.
   */
  getHour(): Int

  /**
   * Returns the minute in the host time zone.
   * @returns A minute from `0` through `59`.
   */
  getMinute(): Int

  /**
   * Returns the second in the host time zone.
   * @returns A second from `0` through `59`.
   */
  getSecond(): Int

  /**
   * Returns the millisecond in the host time zone.
   * @returns A millisecond from `0` through `999`.
   */
  getMillisecond(): Int

  /**
   * Returns the host time zone offset at this instant.
   * @returns The difference from local time to UTC, in minutes: UTC minus
   * local time. Positive values denote zones behind UTC, so a zone at UTC-5
   * returns `300`. This matches the conventional JavaScript timezone offset
   * sign. Note that the `offsetMinutes` parameter of `Date.create` instead
   * uses the ISO 8601 convention where positive values denote zones ahead of
   * UTC.
   */
  getTimezoneOffsetMinutes(): Int

  /**
   * Interprets this instant in UTC for subsequent component access.
   * @returns A date representing the same instant in UTC.
   */
  toUtc(): Date

  /**
   * Interprets this instant in the host local time zone for subsequent
   * component access.
   * @returns A date representing the same instant in local time.
   */
  toLocal(): Date

  /**
   * Formats this instant in UTC using the ISO 8601 extended format.
   * @returns The formatted string, always ending in `Z`. Formatting never fails.
   * @example `Date.fromTimestamp(0).toIsoString()` returns
   * `"1970-01-01T00:00:00.000Z"`.
   */
  toIsoString(): String

  /**
   * Derives a new date by adding a millisecond offset.
   * @param milliseconds The offset to add. Negative values move earlier in time.
   * @returns A new date for the resulting instant.
   */
  addMilliseconds(milliseconds: Int): Date

  /**
   * Derives a date with a different year, validating the resulting calendar
   * date.
   * @param year The replacement year.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the resulting date is invalid, such as February 29 in a non-leap year.
   */
  withYear(year: Int): Promise<Date, Error>

  /**
   * Derives a date with a different month, validating the resulting calendar
   * date.
   * @param month The replacement month.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the resulting day does not exist in the selected month.
   */
  withMonth(month: Month): Promise<Date, Error>

  /**
   * Derives a date with a different day of the month.
   * @param day The replacement one-based day.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the day is outside the legal range for the selected month.
   */
  withDay(day: Int): Promise<Date, Error>

  /**
   * Derives a date with a different hour.
   * @param hour The replacement hour from `0` through `23`.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the hour is outside its legal range.
   */
  withHour(hour: Int): Promise<Date, Error>

  /**
   * Derives a date with a different minute.
   * @param minute The replacement minute from `0` through `59`.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the minute is outside its legal range.
   */
  withMinute(minute: Int): Promise<Date, Error>

  /**
   * Derives a date with a different second.
   * @param second The replacement second from `0` through `59`.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the second is outside its legal range.
   */
  withSecond(second: Int): Promise<Date, Error>

  /**
   * Derives a date with a different millisecond.
   * @param millisecond The replacement millisecond from `0` through `999`.
   * @returns A promise fulfilled with the new date, or rejected with `Error`
   * when the millisecond is outside its legal range.
   */
  withMillisecond(millisecond: Int): Promise<Date, Error>

  /**
   * Implements `Equatable<Date>`.
   * @param other The date to compare with.
   * @returns Whether both dates represent the same instant.
   */
  equals(other: Date): Boolean

  /**
   * Implements `Comparable<Date>`.
   * @param other The date to compare with.
   * @returns The chronological ordering of this date relative to `other`.
   */
  compareTo(other: Date): Ordering

  /**
   * Implements `Hashable`.
   * @returns A hash code consistent with `equals`.
   */
  hashCode(): Int

  /**
   * Formats this date as text.
   * @returns A human-readable representation of the instant.
   */
  toString(): String
}
