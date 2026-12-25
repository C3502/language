/*
 * `std/time` Date runtime: immutable millisecond instants, ISO 8601 parsing
 * and formatting, calendar validation, and host-local time zone conversion.
 *
 * Local-time accessors interpret the instant through the C library's
 * `localtime`/`mktime`, so they follow the same `TZ` environment as Node.js.
 */

#include "tsp_runtime.h"
#include <time.h>

static const char *const tsp_ordering_variants[] = {"Less", "Equal", "Greater",
                                                    "Unordered"};

const TspEnumMeta tsp_std_ordering_meta = {
    .name = "Ordering",
    .type_id = 0xFFFFFFD0u,
    .variant_names = tsp_ordering_variants,
    .variant_count = 4u,
};

static const char *const tsp_month_variants[] = {
    "January", "February", "March",     "April",   "May",      "June",
    "July",    "August",   "September", "October", "November", "December"};

const TspEnumMeta tsp_std_month_meta = {
    .name = "Month",
    .type_id = 0xFFFFFFC0u,
    .variant_names = tsp_month_variants,
    .variant_count = 12u,
};

static const char *const tsp_weekday_variants[] = {
    "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
    "Sunday"};

const TspEnumMeta tsp_std_weekday_meta = {
    .name = "Weekday",
    .type_id = 0xFFFFFFB0u,
    .variant_names = tsp_weekday_variants,
    .variant_count = 7u,
};

#define TSP_DATE_MAX_MS 8640000000000000.0

static bool tsp_date_is_leap(int64_t year) {
  return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
}

static int tsp_date_days_in_month(int64_t year, int month_index) {
  static const int lengths[] = {31, 28, 31, 30, 31, 30,
                                31, 31, 30, 31, 30, 31};
  if (month_index < 0 || month_index > 11) {
    return 0;
  }
  if (month_index == 1 && tsp_date_is_leap(year)) {
    return 29;
  }
  return lengths[month_index];
}

// Days since 1970-01-01 for a proleptic Gregorian date (month is 1-based).
static int64_t tsp_date_days_from_civil(int64_t year, int month, int day) {
  int64_t y = year - (month <= 2 ? 1 : 0);
  int64_t era = (y >= 0 ? y : y - 399) / 400;
  int64_t yoe = y - era * 400;
  int64_t mp = month + (month > 2 ? -3 : 9);
  int64_t doy = (153 * mp + 2) / 5 + day - 1;
  int64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
  return era * 146097 + doe - 719468;
}

static void tsp_date_civil_from_days(int64_t z, int64_t *out_year,
                                     int *out_month, int *out_day) {
  z += 719468;
  int64_t era = (z >= 0 ? z : z - 146096) / 146097;
  int64_t doe = z - era * 146097;
  int64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
  int64_t y = yoe + era * 400;
  int64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
  int64_t mp = (5 * doy + 2) / 153;
  int day = (int)(doy - (153 * mp + 2) / 5 + 1);
  int month = (int)(mp + (mp < 10 ? 3 : -9));
  *out_year = y + (month <= 2 ? 1 : 0);
  *out_month = month;
  *out_day = day;
}

static void tsp_date_split_ms(double milliseconds, int64_t *out_seconds,
                              int *out_millis) {
  double floored = floor(milliseconds / 1000.0);
  int64_t seconds = (int64_t)floored;
  int millis = (int)(milliseconds - floored * 1000.0);
  if (millis < 0) {
    millis = 0;
  }
  if (millis > 999) {
    millis = 999;
  }
  *out_seconds = seconds;
  *out_millis = millis;
}

static TspValue tsp_date_new(double milliseconds, bool utc) {
  TspDate *date = (TspDate *)tsp_alloc(sizeof(TspDate));
  date->header.kind = TSP_OBJ_DATE;
  date->header.type_id = 0;
  date->milliseconds = milliseconds;
  date->utc = utc;
  return tsp_obj(&date->header);
}

static double tsp_date_value(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_DATE)) {
    tsp_trap("expected a Date value");
  }
  return ((TspDate *)value.as.obj)->milliseconds;
}

static bool tsp_date_is_utc(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_DATE)) {
    tsp_trap("expected a Date value");
  }
  return ((TspDate *)value.as.obj)->utc;
}

static bool tsp_date_parts_valid(int64_t year, int month_index, int64_t day,
                                 int64_t hour, int64_t minute, int64_t second,
                                 int64_t millisecond) {
  if (year < -271821 || year > 275760) {
    return false;
  }
  if (month_index < 0 || month_index > 11) {
    return false;
  }
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 ||
      second > 59 || millisecond < 0 || millisecond > 999) {
    return false;
  }
  int days = tsp_date_days_in_month(year, month_index);
  return day >= 1 && day <= days;
}

static bool tsp_date_from_parts(int64_t year, int month_index, int64_t day,
                                int64_t hour, int64_t minute, int64_t second,
                                int64_t millisecond, bool has_offset,
                                int64_t offset_minutes, double *out) {
  if (!tsp_date_parts_valid(year, month_index, day, hour, minute, second,
                            millisecond)) {
    return false;
  }
  int64_t days =
      tsp_date_days_from_civil(year, month_index + 1, (int)day);
  double utc_ms = (double)days * 86400000.0 + (double)hour * 3600000.0 +
                  (double)minute * 60000.0 + (double)second * 1000.0 +
                  (double)millisecond;
  double result;
  if (has_offset) {
    result = utc_ms - (double)offset_minutes * 60000.0;
  } else {
    struct tm tm_value;
    memset(&tm_value, 0, sizeof tm_value);
    tm_value.tm_year = (int)(year - 1900);
    tm_value.tm_mon = month_index;
    tm_value.tm_mday = (int)day;
    tm_value.tm_hour = (int)hour;
    tm_value.tm_min = (int)minute;
    tm_value.tm_sec = (int)second;
    tm_value.tm_isdst = -1;
    time_t local = mktime(&tm_value);
    if (local == (time_t)-1 &&
        !(tm_value.tm_year + 1900 == year && tm_value.tm_mon == month_index &&
          tm_value.tm_mday == day && tm_value.tm_hour == hour &&
          tm_value.tm_min == minute && tm_value.tm_sec == second)) {
      return false;
    }
    if (tm_value.tm_year + 1900 != year || tm_value.tm_mon != month_index ||
        tm_value.tm_mday != day) {
      return false;
    }
    result = (double)local * 1000.0 + (double)millisecond;
  }
  if (!isfinite(result) || fabs(result) > TSP_DATE_MAX_MS) {
    return false;
  }
  *out = result;
  return true;
}

static bool tsp_date_digit(char ch, int *out) {
  if (ch < '0' || ch > '9') {
    return false;
  }
  *out = ch - '0';
  return true;
}

static bool tsp_date_read_digits(const char *text, size_t length, size_t *pos,
                                 size_t count, int64_t *out) {
  if (*pos + count > length) {
    return false;
  }
  int64_t value = 0;
  for (size_t i = 0; i < count; i++) {
    int digit = 0;
    if (!tsp_date_digit(text[*pos + i], &digit)) {
      return false;
    }
    value = value * 10 + digit;
  }
  *pos += count;
  *out = value;
  return true;
}

static bool tsp_date_parse_iso(const char *text, size_t length, double *out) {
  size_t pos = 0;
  int64_t year = 0;
  if (pos < length && (text[pos] == '+' || text[pos] == '-')) {
    bool negative = text[pos] == '-';
    pos++;
    if (!tsp_date_read_digits(text, length, &pos, 6, &year)) {
      return false;
    }
    if (negative) {
      year = -year;
    }
  } else if (!tsp_date_read_digits(text, length, &pos, 4, &year)) {
    return false;
  }
  if (pos >= length || text[pos] != '-') {
    return false;
  }
  pos++;
  int64_t month = 0;
  if (!tsp_date_read_digits(text, length, &pos, 2, &month)) {
    return false;
  }
  if (pos >= length || text[pos] != '-') {
    return false;
  }
  pos++;
  int64_t day = 0;
  if (!tsp_date_read_digits(text, length, &pos, 2, &day)) {
    return false;
  }
  bool has_time = false;
  bool has_offset = false;
  bool is_utc = false;
  int64_t offset_minutes = 0;
  int64_t hour = 0;
  int64_t minute = 0;
  int64_t second = 0;
  int64_t millisecond = 0;
  if (pos < length && (text[pos] == 'T' || text[pos] == 't')) {
    has_time = true;
    pos++;
    if (!tsp_date_read_digits(text, length, &pos, 2, &hour) || pos >= length ||
        text[pos] != ':') {
      return false;
    }
    pos++;
    if (!tsp_date_read_digits(text, length, &pos, 2, &minute)) {
      return false;
    }
    if (pos < length && text[pos] == ':') {
      pos++;
      if (!tsp_date_read_digits(text, length, &pos, 2, &second)) {
        return false;
      }
      if (pos < length && text[pos] == '.') {
        pos++;
        size_t start = pos;
        int64_t fraction = 0;
        while (pos < length && text[pos] >= '0' && text[pos] <= '9') {
          if (pos - start < 3) {
            fraction = fraction * 10 + (text[pos] - '0');
          }
          pos++;
        }
        size_t digits = pos - start;
        if (digits == 0 || digits > 9) {
          return false;
        }
        while (digits < 3) {
          fraction *= 10;
          digits++;
        }
        millisecond = fraction;
      }
    }
    if (pos < length && (text[pos] == 'Z' || text[pos] == 'z')) {
      pos++;
      is_utc = true;
    } else if (pos < length && (text[pos] == '+' || text[pos] == '-')) {
      bool negative = text[pos] == '-';
      pos++;
      int64_t offset_hour = 0;
      int64_t offset_minute = 0;
      if (!tsp_date_read_digits(text, length, &pos, 2, &offset_hour)) {
        return false;
      }
      if (pos < length && text[pos] == ':') {
        pos++;
      }
      if (!tsp_date_read_digits(text, length, &pos, 2, &offset_minute)) {
        return false;
      }
      if (offset_hour > 23 || offset_minute > 59) {
        return false;
      }
      offset_minutes = offset_hour * 60 + offset_minute;
      if (negative) {
        offset_minutes = -offset_minutes;
      }
      has_offset = true;
    }
  }
  if (pos != length) {
    return false;
  }
  if (!has_time) {
    is_utc = true;
  }
  if (is_utc) {
    has_offset = true;
    offset_minutes = 0;
  }
  return tsp_date_from_parts(year, (int)(month - 1), day, hour, minute, second,
                             millisecond, has_offset, offset_minutes, out);
}

void tsp_date_format_iso(double milliseconds, char *out, size_t capacity) {
  if (!isfinite(milliseconds) || fabs(milliseconds) > TSP_DATE_MAX_MS) {
    snprintf(out, capacity, "Invalid Date");
    return;
  }
  int64_t seconds = 0;
  int millis = 0;
  tsp_date_split_ms(milliseconds, &seconds, &millis);
  int64_t days = seconds / 86400;
  int64_t remainder = seconds % 86400;
  if (remainder < 0) {
    remainder += 86400;
    days -= 1;
  }
  int64_t year = 0;
  int month = 0;
  int day = 0;
  tsp_date_civil_from_days(days, &year, &month, &day);
  int hour = (int)(remainder / 3600);
  int minute = (int)((remainder % 3600) / 60);
  int second = (int)(remainder % 60);
  char year_text[16];
  if (year >= 0 && year <= 9999) {
    snprintf(year_text, sizeof year_text, "%04" PRId64, year);
  } else {
    snprintf(year_text, sizeof year_text, "%+07" PRId64, year);
  }
  snprintf(out, capacity, "%s-%02d-%02dT%02d:%02d:%02d.%03dZ", year_text,
           month, day, hour, minute, second, millis);
}

static TspValue tsp_date_resolved(TspValue value) {
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_date_rejected(const char *message) {
  TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[0] = tsp_std_error_new("Error", message);
  roots[1] = tsp_promise_rejected(roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static double tsp_date_now_ms(void) {
  struct timespec ts;
  if (timespec_get(&ts, TIME_UTC) == TIME_UTC) {
    return (double)ts.tv_sec * 1000.0 + (double)(ts.tv_nsec / 1000000);
  }
  return (double)time(NULL) * 1000.0;
}

static int64_t tsp_date_int_arg(TspValue value, const char *label) {
  if (value.tag != TSP_VAL_INT) {
    tsp_trapf("%s expects an Int", label);
  }
  return value.as.i;
}

static int tsp_date_month_index(TspValue value, const char *label) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ENUM)) {
    TspEnum *enumeration = (TspEnum *)value.as.obj;
    if (enumeration->meta == &tsp_std_month_meta) {
      return (int)enumeration->variant;
    }
  }
  if (value.tag == TSP_VAL_INT) {
    return (int)(value.as.i - 1);
  }
  tsp_trapf("%s must be a Month", label);
}

static TspValue tsp_date_parse_call(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("Date.parse expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  double millis = 0.0;
  if (!tsp_date_parse_iso(string->bytes, string->byte_len, &millis)) {
    static const char prefix[] = "Date.parse: invalid date \"";
    size_t message_len = sizeof prefix - 1u + string->byte_len + 1u;
    char *message = (char *)malloc(message_len + 1u);
    if (message == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(message, prefix, sizeof prefix - 1u);
    memcpy(message + sizeof prefix - 1u, string->bytes, string->byte_len);
    message[sizeof prefix - 1u + string->byte_len] = '"';
    message[message_len] = '\0';
    TspValue rejected = tsp_date_rejected(message);
    free(message);
    return rejected;
  }
  return tsp_date_resolved(tsp_date_new(millis, false));
}

static TspValue tsp_date_create_call(uint32_t argc, TspValue *args) {
  if (argc < 3) {
    tsp_trap("Date.create expects year, month, and day");
  }
  int64_t year = tsp_date_int_arg(args[0], "Date.create year");
  int month_index = tsp_date_month_index(args[1], "Date.create month");
  int64_t day = tsp_date_int_arg(args[2], "Date.create day");
  int64_t hour = argc > 3 ? tsp_date_int_arg(args[3], "Date.create hour") : 0;
  int64_t minute =
      argc > 4 ? tsp_date_int_arg(args[4], "Date.create minute") : 0;
  int64_t second =
      argc > 5 ? tsp_date_int_arg(args[5], "Date.create second") : 0;
  int64_t millisecond =
      argc > 6 ? tsp_date_int_arg(args[6], "Date.create millisecond") : 0;
  bool has_offset = argc > 7 && !tsp_is_nullish(args[7]);
  int64_t offset_minutes =
      has_offset ? tsp_date_int_arg(args[7], "Date.create offsetMinutes") : 0;
  double millis = 0.0;
  if (!tsp_date_from_parts(year, month_index, day, hour, minute, second,
                           millisecond, has_offset, offset_minutes, &millis)) {
    return tsp_date_rejected("Date.create: invalid calendar date");
  }
  return tsp_date_resolved(tsp_date_new(millis, false));
}

TspValue tsp_date_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Date.now") == 0) {
    return tsp_date_new(tsp_date_now_ms(), false);
  }
  if (strcmp(name, "Date.utc") == 0) {
    return tsp_date_new(tsp_date_now_ms(), true);
  }
  if (strcmp(name, "Date.timestamp") == 0) {
    return tsp_int((int64_t)tsp_date_now_ms());
  }
  if (strcmp(name, "Date.fromTimestamp") == 0) {
    if (argc == 0 || args[0].tag != TSP_VAL_INT) {
      tsp_trap("Date.fromTimestamp expects an Int");
    }
    return tsp_date_new((double)args[0].as.i, false);
  }
  if (strcmp(name, "Date.parse") == 0) {
    return tsp_date_parse_call(argc, args);
  }
  if (strcmp(name, "Date.create") == 0) {
    return tsp_date_create_call(argc, args);
  }
  tsp_trapf("unknown Date builtin: %s", name);
}

static void tsp_date_local_components(double milliseconds, int64_t *out_year,
                                      int *out_month_index, int *out_day,
                                      int *out_weekday, int *out_hour,
                                      int *out_minute, int *out_second,
                                      int *out_millisecond) {
  int64_t seconds = 0;
  int millis = 0;
  tsp_date_split_ms(milliseconds, &seconds, &millis);
  time_t t = (time_t)seconds;
  struct tm *local = localtime(&t);
  if (local == NULL) {
    tsp_trap("invalid Date");
  }
  *out_year = (int64_t)local->tm_year + 1900;
  *out_month_index = local->tm_mon;
  *out_day = local->tm_mday;
  *out_weekday = local->tm_wday;
  *out_hour = local->tm_hour;
  *out_minute = local->tm_min;
  *out_second = local->tm_sec;
  *out_millisecond = millis;
}

static void tsp_date_utc_components(double milliseconds, int64_t *out_year,
                                    int *out_month_index, int *out_day,
                                    int *out_weekday, int *out_hour,
                                    int *out_minute, int *out_second,
                                    int *out_millisecond) {
  int64_t seconds = 0;
  int millis = 0;
  tsp_date_split_ms(milliseconds, &seconds, &millis);
  int64_t days = seconds / 86400;
  int64_t remainder = seconds % 86400;
  if (remainder < 0) {
    remainder += 86400;
    days -= 1;
  }
  int64_t year = 0;
  int month = 0;
  int day = 0;
  tsp_date_civil_from_days(days, &year, &month, &day);
  int64_t weekday = (days + 4) % 7; // 1970-01-01 was a Thursday.
  if (weekday < 0) {
    weekday += 7;
  }
  *out_year = year;
  *out_month_index = month - 1;
  *out_day = day;
  *out_weekday = (int)weekday;
  *out_hour = (int)(remainder / 3600);
  *out_minute = (int)((remainder % 3600) / 60);
  *out_second = (int)(remainder % 60);
  *out_millisecond = millis;
}

static TspValue tsp_date_derive_promise(int64_t year, int month_index,
                                        int64_t day, int64_t hour,
                                        int64_t minute, int64_t second,
                                        int64_t millisecond, bool utc) {
  double millis = 0.0;
  if (!tsp_date_from_parts(year, month_index, day, hour, minute, second,
                           millisecond, utc, 0, &millis)) {
    return tsp_date_rejected("Date: invalid calendar date");
  }
  return tsp_date_resolved(tsp_date_new(millis, utc));
}

TspValue tsp_date_method(TspValue receiver, const char *name, uint32_t argc,
                         TspValue *args) {
  double milliseconds = tsp_date_value(receiver);
  bool utc = tsp_date_is_utc(receiver);
  if (strcmp(name, "getTimestamp") == 0) {
    return tsp_int((int64_t)trunc(milliseconds));
  }
  if (strcmp(name, "toString") == 0) {
    char buffer[64];
    if (!isfinite(milliseconds) || fabs(milliseconds) > TSP_DATE_MAX_MS) {
      tsp_trap("invalid Date");
    }
    tsp_date_format_iso(milliseconds, buffer, sizeof buffer);
    return tsp_str_from_cstr(buffer);
  }
  if (strcmp(name, "toIsoString") == 0) {
    char buffer[64];
    if (!isfinite(milliseconds) || fabs(milliseconds) > TSP_DATE_MAX_MS) {
      tsp_trap("invalid Date");
    }
    tsp_date_format_iso(milliseconds, buffer, sizeof buffer);
    return tsp_str_from_cstr(buffer);
  }
  if (strcmp(name, "toUtc") == 0 || strcmp(name, "toLocal") == 0) {
    return tsp_date_new(milliseconds, strcmp(name, "toUtc") == 0);
  }
  if (strcmp(name, "addMilliseconds") == 0) {
    if (argc == 0 || args[0].tag != TSP_VAL_INT) {
      tsp_trap("addMilliseconds expects an Int");
    }
    return tsp_date_new(milliseconds + (double)args[0].as.i, utc);
  }
  if (strcmp(name, "equals") == 0) {
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_DATE)) {
      return tsp_bool(false);
    }
    return tsp_bool(tsp_date_value(args[0]) == milliseconds);
  }
  if (strcmp(name, "compareTo") == 0) {
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_DATE)) {
      tsp_trap("compareTo expects a Date");
    }
    double other = tsp_date_value(args[0]);
    uint32_t tag = milliseconds < other ? 0u : (milliseconds > other ? 2u : 1u);
    return tsp_enum_new(&tsp_std_ordering_meta, tag, 0u, NULL);
  }
  if (strcmp(name, "hashCode") == 0) {
    return tsp_int((int64_t)trunc(milliseconds));
  }
  int64_t year = 0;
  int month_index = 0;
  int day = 0;
  int weekday = 0;
  int hour = 0;
  int minute = 0;
  int second = 0;
  int millisecond = 0;
  if (strcmp(name, "getTimezoneOffsetMinutes") == 0) {
    int64_t seconds = 0;
    int millis = 0;
    tsp_date_split_ms(milliseconds, &seconds, &millis);
    int64_t local_year = 0;
    int local_month = 0;
    int local_day = 0;
    int local_weekday = 0;
    int local_hour = 0;
    int local_minute = 0;
    int local_second = 0;
    int local_millisecond = 0;
    tsp_date_local_components(milliseconds, &local_year, &local_month,
                              &local_day, &local_weekday, &local_hour,
                              &local_minute, &local_second,
                              &local_millisecond);
    int64_t local_as_utc =
        tsp_date_days_from_civil(local_year, local_month + 1, local_day) *
            86400 +
        (int64_t)local_hour * 3600 + (int64_t)local_minute * 60 +
        (int64_t)local_second;
    int64_t offset = (seconds - local_as_utc) / 60;
    return tsp_int(offset);
  }
  if (utc) {
    tsp_date_utc_components(milliseconds, &year, &month_index, &day, &weekday,
                            &hour, &minute, &second, &millisecond);
  } else {
    tsp_date_local_components(milliseconds, &year, &month_index, &day,
                              &weekday, &hour, &minute, &second, &millisecond);
  }
  if (strcmp(name, "getYear") == 0) {
    return tsp_int(year);
  }
  if (strcmp(name, "getMonth") == 0) {
    return tsp_enum_new(&tsp_std_month_meta, (uint32_t)month_index, 0u, NULL);
  }
  if (strcmp(name, "getDay") == 0) {
    return tsp_int(day);
  }
  if (strcmp(name, "getWeekday") == 0) {
    uint32_t index = weekday == 0 ? 6u : (uint32_t)(weekday - 1);
    return tsp_enum_new(&tsp_std_weekday_meta, index, 0u, NULL);
  }
  if (strcmp(name, "getHour") == 0) {
    return tsp_int(hour);
  }
  if (strcmp(name, "getMinute") == 0) {
    return tsp_int(minute);
  }
  if (strcmp(name, "getSecond") == 0) {
    return tsp_int(second);
  }
  if (strcmp(name, "getMillisecond") == 0) {
    return tsp_int(millisecond);
  }
  if (strcmp(name, "withYear") == 0) {
    if (argc == 0) {
      tsp_trap("withYear expects an Int");
    }
    return tsp_date_derive_promise(tsp_date_int_arg(args[0], "withYear"),
                                   month_index, day, hour, minute, second,
                                   millisecond, utc);
  }
  if (strcmp(name, "withMonth") == 0) {
    if (argc == 0) {
      tsp_trap("withMonth expects a Month");
    }
    return tsp_date_derive_promise(year,
                                   tsp_date_month_index(args[0], "withMonth"),
                                   day, hour, minute, second, millisecond, utc);
  }
  if (strcmp(name, "withDay") == 0) {
    if (argc == 0) {
      tsp_trap("withDay expects an Int");
    }
    return tsp_date_derive_promise(year, month_index,
                                   tsp_date_int_arg(args[0], "withDay"), hour,
                                   minute, second, millisecond, utc);
  }
  if (strcmp(name, "withHour") == 0) {
    if (argc == 0) {
      tsp_trap("withHour expects an Int");
    }
    return tsp_date_derive_promise(year, month_index, day,
                                   tsp_date_int_arg(args[0], "withHour"),
                                   minute, second, millisecond, utc);
  }
  if (strcmp(name, "withMinute") == 0) {
    if (argc == 0) {
      tsp_trap("withMinute expects an Int");
    }
    return tsp_date_derive_promise(year, month_index, day, hour,
                                   tsp_date_int_arg(args[0], "withMinute"),
                                   second, millisecond, utc);
  }
  if (strcmp(name, "withSecond") == 0) {
    if (argc == 0) {
      tsp_trap("withSecond expects an Int");
    }
    return tsp_date_derive_promise(year, month_index, day, hour, minute,
                                   tsp_date_int_arg(args[0], "withSecond"),
                                   millisecond, utc);
  }
  if (strcmp(name, "withMillisecond") == 0) {
    if (argc == 0) {
      tsp_trap("withMillisecond expects an Int");
    }
    return tsp_date_derive_promise(
        year, month_index, day, hour, minute, second,
        tsp_date_int_arg(args[0], "withMillisecond"), utc);
  }
  tsp_trapf("Date method not found: %s", name);
}
