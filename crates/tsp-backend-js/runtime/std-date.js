function __tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond) {
  if (!Number.isInteger(year) || !Number.isInteger(monthIndex) || !Number.isInteger(day)) return false;
  if (!Number.isInteger(hour) || !Number.isInteger(minute) || !Number.isInteger(second) || !Number.isInteger(millisecond)) return false;
  if (year < -271821 || year > 275760) return false;
  if (monthIndex < 0 || monthIndex > 11) return false;
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 59) return false;
  if (millisecond < 0 || millisecond > 999) return false;
  const days = __tsp_days_in_month(year, monthIndex);
  return day >= 1 && day <= days;
}

function __tsp_days_in_month(year, monthIndex) {
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const lengths = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
  return lengths[monthIndex];
}

function __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) {
  const date = new Date(0);
  date.setUTCFullYear(year, monthIndex, day);
  date.setUTCHours(hour, minute, second, millisecond);
  return date.getTime();
}

function __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond) {
  const date = new Date(0);
  date.setFullYear(year, monthIndex, day);
  date.setHours(hour, minute, second, millisecond);
  return date.getTime();
}

function __tsp_month_index(value, label) {
  if (value && value.__tsp_enum === true && value.enumId === __TSP_MONTH_ENUM) {
    return Number(value.tag);
  }
  if (typeof value === "bigint") return Number(value) - 1;
  if (typeof value === "number") return value - 1;
  __tsp_trap(`${label} must be a Month`);
}

function __tsp_date_from_parts(year, monthIndex, day, hour, minute, second, millisecond, offsetMinutes) {
  if (!__tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond)) {
    return null;
  }
  let millis;
  if (offsetMinutes === undefined || offsetMinutes === null) {
    millis = __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond);
  } else {
    if (!Number.isInteger(offsetMinutes)) return null;
    millis =
      __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) - offsetMinutes * 60000;
  }
  if (!Number.isFinite(millis) || Math.abs(millis) > 8640000000000000) return null;
  return millis;
}

function __tsp_parse_iso(text) {
  const match = /^([+-]\d{6}|\d{4})-(\d{2})-(\d{2})(?:[Tt](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(?:([Zz])|([+-])(\d{2}):?(\d{2}))?)?$/.exec(text);
  if (!match) return null;
  const year = Number(match[1]);
  const monthIndex = Number(match[2]) - 1;
  const day = Number(match[3]);
  const hasTime = match[4] !== undefined;
  if (match[2] === "00" || match[3] === "00") return null;
  const hour = hasTime ? Number(match[4]) : 0;
  const minute = hasTime ? Number(match[5]) : 0;
  const second = match[6] !== undefined ? Number(match[6]) : 0;
  let millisecond = 0;
  if (match[7] !== undefined) {
    millisecond = Number((match[7] + "000").slice(0, 3));
  }
  if (!__tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond)) return null;
  if (!hasTime) {
    return __tsp_utc_millis(year, monthIndex, day, 0, 0, 0, 0);
  }
  if (match[8] !== undefined) {
    return __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond);
  }
  if (match[9] !== undefined) {
    const offsetHour = Number(match[10]);
    const offsetMinute = Number(match[11]);
    if (offsetHour > 23 || offsetMinute > 59) return null;
    const offset = (offsetHour * 60 + offsetMinute) * (match[9] === "-" ? -1 : 1);
    return __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) - offset * 60000;
  }
  return __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond);
}

// Mirrors `date::checked_timestamp` in the Rust runtime: truncate toward zero
// and reject non-finite or out-of-Int64 values before converting to BigInt.
function __tsp_date_checked_timestamp(milliseconds) {
  if (!Number.isFinite(milliseconds)) __tsp_trap("Date timestamp is outside the Int range");
  const truncated = Math.trunc(milliseconds);
  if (truncated < Number(__TSP_I64_MIN) || truncated >= Number(__TSP_I64_MAX)) {
    __tsp_trap("Date timestamp is outside the Int range");
  }
  return BigInt(truncated);
}

class __TspDate {
  constructor(milliseconds, utc) {
    this._milliseconds = milliseconds;
    this._utc = utc === true;
  }
  getTimestamp() {
    return __tsp_date_checked_timestamp(this._milliseconds);
  }
  _local() {
    return new Date(this._milliseconds);
  }
  _components() {
    const date = this._local();
    if (this._utc) {
      return [
        date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate(), date.getUTCDay(),
        date.getUTCHours(), date.getUTCMinutes(), date.getUTCSeconds(), date.getUTCMilliseconds(),
      ];
    }
    return [
      date.getFullYear(), date.getMonth(), date.getDate(), date.getDay(),
      date.getHours(), date.getMinutes(), date.getSeconds(), date.getMilliseconds(),
    ];
  }
  getYear() {
    return BigInt(this._components()[0]);
  }
  getMonth() {
    return __tsp_enum(__TSP_MONTH_ENUM, this._components()[1]);
  }
  getDay() {
    return BigInt(this._components()[2]);
  }
  getWeekday() {
    const weekday = this._components()[3];
    return __tsp_enum(__TSP_WEEKDAY_ENUM, weekday === 0 ? 6 : weekday - 1);
  }
  getHour() {
    return BigInt(this._components()[4]);
  }
  getMinute() {
    return BigInt(this._components()[5]);
  }
  getSecond() {
    return BigInt(this._components()[6]);
  }
  getMillisecond() {
    return BigInt(this._components()[7]);
  }
  getTimezoneOffsetMinutes() {
    return BigInt(this._local().getTimezoneOffset());
  }
  toUtc() {
    return new __TspDate(this._milliseconds, true);
  }
  toLocal() {
    return new __TspDate(this._milliseconds, false);
  }
  toIsoString() {
    const date = new Date(this._milliseconds);
    if (Number.isNaN(date.getTime())) __tsp_trap("invalid Date");
    return date.toISOString();
  }
  addMilliseconds(milliseconds) {
    return new __TspDate(this._milliseconds + Number(__tsp_i64(milliseconds)), this._utc);
  }
  _derive(year, monthIndex, day, hour, minute, second, millisecond) {
    return new Promise((resolve, reject) => {
      const millis = __tsp_date_from_parts(year, monthIndex, day, hour, minute, second, millisecond, undefined);
      if (millis === null) reject(new Error("Date: invalid calendar date"));
      else resolve(new __TspDate(millis, this._utc));
    });
  }
  _deriveLocal(replacer) {
    return new Promise((resolve, reject) => {
      const [year, monthIndex, day, , hour, minute, second, millisecond] = this._components();
      const next = replacer(year, monthIndex, day, hour, minute, second, millisecond);
      const millis = __tsp_date_from_parts(
        next[0], next[1], next[2], next[3], next[4], next[5], next[6], this._utc ? 0 : undefined
      );
      if (millis === null) reject(new Error("Date: invalid calendar date"));
      else resolve(new __TspDate(millis, this._utc));
    });
  }
  withYear(year) {
    const value = Number(__tsp_i64(year));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [value, mo, d, h, mi, s, ms]);
  }
  withMonth(month) {
    const value = __tsp_month_index(month, "month");
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, value, d, h, mi, s, ms]);
  }
  withDay(day) {
    const value = Number(__tsp_i64(day));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, value, h, mi, s, ms]);
  }
  withHour(hour) {
    const value = Number(__tsp_i64(hour));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, value, mi, s, ms]);
  }
  withMinute(minute) {
    const value = Number(__tsp_i64(minute));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, value, s, ms]);
  }
  withSecond(second) {
    const value = Number(__tsp_i64(second));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, mi, value, ms]);
  }
  withMillisecond(millisecond) {
    const value = Number(__tsp_i64(millisecond));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, mi, s, value]);
  }
  equals(other) {
    return other instanceof __TspDate && other._milliseconds === this._milliseconds;
  }
  compareTo(other) {
    if (!(other instanceof __TspDate)) __tsp_trap("compareTo expects a Date");
    const tag = this._milliseconds < other._milliseconds ? 0 : this._milliseconds > other._milliseconds ? 2 : 1;
    return __tsp_enum(__TSP_ORDERING_ENUM, tag);
  }
  hashCode() {
    return __tsp_date_checked_timestamp(this._milliseconds);
  }
  toString() {
    return this.toIsoString();
  }
}

const __tsp_date_namespace = {
  now() {
    return new __TspDate(Date.now());
  },
  utc() {
    return new __TspDate(Date.now(), true);
  },
  timestamp() {
    return BigInt(Date.now());
  },
  fromTimestamp(milliseconds) {
    return new __TspDate(Number(__tsp_i64(milliseconds)));
  },
  parse(text) {
    return new Promise((resolve, reject) => {
      const source = String(text);
      const value = __tsp_parse_iso(source);
      if (
        value === null ||
        !Number.isFinite(value) ||
        Math.abs(value) > 8640000000000000
      ) {
        reject(new Error(`Date.parse: invalid date "${source}"`));
      } else {
        resolve(new __TspDate(value));
      }
    });
  },
  create(year, month, day, hour, minute, second, millisecond, offsetMinutes) {
    return new Promise((resolve, reject) => {
      const y = Number(__tsp_i64(year));
      const mo = __tsp_month_index(month, "month");
      const d = Number(__tsp_i64(day));
      const h = hour === undefined ? 0 : Number(__tsp_i64(hour));
      const mi = minute === undefined ? 0 : Number(__tsp_i64(minute));
      const s = second === undefined ? 0 : Number(__tsp_i64(second));
      const ms = millisecond === undefined ? 0 : Number(__tsp_i64(millisecond));
      const offset = offsetMinutes === undefined ? undefined : Number(__tsp_i64(offsetMinutes));
      const millis = __tsp_date_from_parts(y, mo, d, h, mi, s, ms, offset);
      if (millis === null) reject(new Error("Date.create: invalid calendar date"));
      else resolve(new __TspDate(millis));
    });
  },
};


__tsp_std.Date = __tsp_date_namespace;
Object.assign(__tsp_std, {
  Month: Object.freeze({
    January: __tsp_enum(__TSP_MONTH_ENUM, 0),
    February: __tsp_enum(__TSP_MONTH_ENUM, 1),
    March: __tsp_enum(__TSP_MONTH_ENUM, 2),
    April: __tsp_enum(__TSP_MONTH_ENUM, 3),
    May: __tsp_enum(__TSP_MONTH_ENUM, 4),
    June: __tsp_enum(__TSP_MONTH_ENUM, 5),
    July: __tsp_enum(__TSP_MONTH_ENUM, 6),
    August: __tsp_enum(__TSP_MONTH_ENUM, 7),
    September: __tsp_enum(__TSP_MONTH_ENUM, 8),
    October: __tsp_enum(__TSP_MONTH_ENUM, 9),
    November: __tsp_enum(__TSP_MONTH_ENUM, 10),
    December: __tsp_enum(__TSP_MONTH_ENUM, 11),
  }),
  Weekday: Object.freeze({
    Monday: __tsp_enum(__TSP_WEEKDAY_ENUM, 0),
    Tuesday: __tsp_enum(__TSP_WEEKDAY_ENUM, 1),
    Wednesday: __tsp_enum(__TSP_WEEKDAY_ENUM, 2),
    Thursday: __tsp_enum(__TSP_WEEKDAY_ENUM, 3),
    Friday: __tsp_enum(__TSP_WEEKDAY_ENUM, 4),
    Saturday: __tsp_enum(__TSP_WEEKDAY_ENUM, 5),
    Sunday: __tsp_enum(__TSP_WEEKDAY_ENUM, 6),
  }),
});
