/*
 * Thin `std/time` Date runtime wrappers. Calendar arithmetic, ISO parsing and
 * formatting are implemented by `tsp-runtime`; this file retains enum
 * metadata and the two private host time-zone hooks backed by the C library.
 */
#if !defined(_WIN32) && !defined(_POSIX_C_SOURCE)
#define _POSIX_C_SOURCE 200809L
#endif

#include "tsp_runtime.h"
#include <errno.h>
#include <time.h>

static const char *const tsp_month_variants[] = {
    "January", "February", "March", "April", "May", "June", "July",
    "August", "September", "October", "November", "December"};
const TspEnumMeta tsp_std_month_meta = {
    .name = "Month", .type_id = 0xFFFFFFC0u,
    .variant_names = tsp_month_variants, .variant_count = 12u};

static const char *const tsp_weekday_variants[] = {
    "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"};
const TspEnumMeta tsp_std_weekday_meta = {
    .name = "Weekday", .type_id = 0xFFFFFFB0u,
    .variant_names = tsp_weekday_variants, .variant_count = 7u};

static bool tsp_date_localtime(time_t seconds, struct tm *out) {
#ifdef _WIN32
  return localtime_s(out, &seconds) == 0;
#else
  return localtime_r(&seconds, out) != NULL;
#endif
}

static bool tsp_date_matches_local(time_t seconds, const struct tm *wall) {
  struct tm actual;
  return tsp_date_localtime(seconds, &actual) &&
         wall->tm_year == actual.tm_year && wall->tm_mon == actual.tm_mon &&
         wall->tm_mday == actual.tm_mday && wall->tm_hour == actual.tm_hour &&
         wall->tm_min == actual.tm_min && wall->tm_sec == actual.tm_sec;
}

static bool tsp_date_probe_local(const struct tm *wall, int isdst,
                                 time_t *out) {
  struct tm probe = *wall;
  probe.tm_isdst = isdst;
  errno = 0;
  *out = mktime(&probe);
  return (*out != (time_t)-1 || errno != EOVERFLOW) &&
         tsp_date_matches_local(*out, wall);
}

/* Passed by address to Rust's Date FFI; convert local civil time to UTC. */
static bool tsp_date_host_local_to_utc(int64_t year, int32_t month_index,
                                       int32_t day, int32_t hour,
                                       int32_t minute, int32_t second,
                                       int64_t *out_seconds) {
  struct tm value;
  memset(&value, 0, sizeof value);
  if (year < (int64_t)INT_MIN + 1900 || year > (int64_t)INT_MAX + 1900) {
    return false;
  }
  value.tm_year = (int)(year - 1900);
  value.tm_mon = month_index;
  value.tm_mday = day;
  value.tm_hour = hour;
  value.tm_min = minute;
  value.tm_sec = second;

  /* An overlap can represent two instants; match JS by taking the earlier one. */
  time_t dst, standard;
  bool dst_exact = tsp_date_probe_local(&value, 1, &dst);
  bool standard_exact = tsp_date_probe_local(&value, 0, &standard);
  if (dst_exact || standard_exact) {
    *out_seconds = (int64_t)(dst_exact && (!standard_exact || dst < standard)
                                ? dst : standard);
    return true;
  }

  /* Let the host normalize nonexistent local times in a spring-forward gap. */
  value.tm_isdst = -1;
  errno = 0;
  time_t local = mktime(&value);
  if (local == (time_t)-1) {
    if (errno == EOVERFLOW) {
      return false;
    }
    /*
     * `mktime` uses -1 as both a valid timestamp (one second before the
     * epoch) and its failure sentinel.  Accept it only when the normalized
     * civil components really describe that instant; otherwise propagate the
     * host conversion failure instead of manufacturing a valid date.
     */
    if (!tsp_date_matches_local(local, &value)) {
      return false;
    }
  }
  *out_seconds = (int64_t)local;
  return true;
}

/* Passed by address to Rust's Date FFI after it has validated the instant. */
static bool tsp_date_host_local_components(double milliseconds, int64_t *out) {
  double floored = floor(milliseconds / 1000.0);
  if (floored < (double)INT64_MIN || floored > (double)INT64_MAX) {
    return false;
  }
  if (sizeof(time_t) < sizeof(int64_t)) {
    const unsigned bits = (unsigned)(sizeof(time_t) * CHAR_BIT);
    const double minimum = -ldexp(1.0, (int)bits - 1);
    const double maximum = ldexp(1.0, (int)bits - 1) - 1.0;
    if (floored < minimum || floored > maximum) {
      return false;
    }
  }
  time_t seconds = (time_t)floored;
  int millis = (int)(milliseconds - floored * 1000.0);
  if (millis < 0) millis = 0;
  if (millis > 999) millis = 999;
  struct tm local_buf;
  if (!tsp_date_localtime(seconds, &local_buf)) {
    return false;
  }
  out[0] = (int64_t)local_buf.tm_year + 1900;
  out[1] = local_buf.tm_mon;
  out[2] = local_buf.tm_mday;
  out[3] = local_buf.tm_wday;
  out[4] = local_buf.tm_hour;
  out[5] = local_buf.tm_min;
  out[6] = local_buf.tm_sec;
  out[7] = millis;
  return true;
}

static void tsp_date_format_iso(double milliseconds, char *out, size_t capacity);
static TspValue tsp_date_method(TspValue receiver, const char *name,
                                uint32_t argc, TspValue *args);

static TspValue tsp_date_new(double milliseconds, bool utc) {
  TspDate *date = (TspDate *)tsp_alloc(sizeof(TspDate));
  date->header.kind = TSP_OBJ_DATE;
  date->header.type_id = 0;
  date->milliseconds = milliseconds;
  date->utc = utc;
  tsp_install_date_formatter(tsp_date_format_iso);
  tsp_install_date_method(tsp_date_method);
  return tsp_obj(&date->header);
}

static double tsp_date_value(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_DATE)) {
    tsp_trap("expected a Date value");
  }
  return ((TspDate *)value.as.obj)->milliseconds;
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
  return tsp_rt_date_now_ms();
}

static int64_t tsp_date_int_arg(TspValue value, const char *label) {
  if (value.tag != TSP_VAL_INT) tsp_trapf("%s expects an Int", label);
  return value.as.i;
}

static int64_t tsp_date_month_index(TspValue value, const char *label) {
  if (tsp_is_obj_kind(value, TSP_OBJ_ENUM) &&
      ((TspEnum *)value.as.obj)->meta == &tsp_std_month_meta) {
    return (int64_t)((TspEnum *)value.as.obj)->variant;
  }
  if (value.tag == TSP_VAL_INT) {
    return value.as.i == INT64_MIN ? INT64_MIN : value.as.i - 1;
  }
  tsp_trapf("%s must be a Month", label);
}

static double tsp_date_from_parts_ffi(int64_t year, int64_t month_index, int64_t day,
                                      int64_t hour, int64_t minute, int64_t second,
                                      int64_t millisecond, bool has_offset,
                                      int64_t offset_minutes, bool *valid) {
  double result = 0.0;
  TspRtStatus status = tsp_rt_date_from_parts(
      year, month_index, day, hour, minute, second, millisecond, has_offset, offset_minutes,
      tsp_date_host_local_to_utc, &result);
  if (status == TSP_RT_INVALID_ARGUMENT) {
    *valid = false;
    return 0.0;
  }
  *valid = status == TSP_RT_OK;
  return result;
}

static TspValue tsp_date_parse_call(uint32_t argc, TspValue *args) {
  if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    tsp_trap("Date.parse expects a String");
  }
  TspString *string = (TspString *)args[0].as.obj;
  double millis = 0.0;
  TspRtStatus status = tsp_rt_date_parse_iso(
      (const uint8_t *)string->bytes, string->byte_len,
      tsp_date_host_local_to_utc, &millis);
  if (status != TSP_RT_OK) {
    static const char prefix[] = "Date.parse: invalid date \"";
    size_t message_len =
        tsp_size_add(tsp_size_add(sizeof prefix - 1u, string->byte_len), 1u);
    char *message =
        (char *)tsp_buf_alloc_atomic(tsp_size_add(message_len, 1u));
    if (message == NULL) tsp_trap("out of memory");
    memcpy(message, prefix, sizeof prefix - 1u);
    memcpy(message + sizeof prefix - 1u, string->bytes, string->byte_len);
    message[sizeof prefix - 1u + string->byte_len] = '"';
    message[message_len] = '\0';
    TspValue rejected = tsp_date_rejected(message);
    tsp_buf_free_atomic_accounted(message,
                                  tsp_size_add(message_len, 1u));
    return rejected;
  }
  return tsp_date_resolved(tsp_date_new(millis, false));
}

static TspValue tsp_date_create_call(uint32_t argc, TspValue *args) {
  if (argc < 3) tsp_trap("Date.create expects year, month, and day");
  int64_t year = tsp_date_int_arg(args[0], "Date.create year");
  int64_t month_index = tsp_date_month_index(args[1], "Date.create month");
  int64_t day = tsp_date_int_arg(args[2], "Date.create day");
  int64_t hour = argc > 3 ? tsp_date_int_arg(args[3], "Date.create hour") : 0;
  int64_t minute = argc > 4 ? tsp_date_int_arg(args[4], "Date.create minute") : 0;
  int64_t second = argc > 5 ? tsp_date_int_arg(args[5], "Date.create second") : 0;
  int64_t millis = argc > 6 ? tsp_date_int_arg(args[6], "Date.create millisecond") : 0;
  bool has_offset = argc > 7 && !tsp_is_nullish(args[7]);
  int64_t offset = has_offset ? tsp_date_int_arg(args[7], "Date.create offsetMinutes") : 0;
  bool valid = false;
  double result = tsp_date_from_parts_ffi(year, month_index, day, hour, minute,
                                           second, millis, has_offset, offset, &valid);
  if (!valid) return tsp_date_rejected("Date.create: invalid calendar date");
  return tsp_date_resolved(tsp_date_new(result, false));
}

TspValue tsp_date_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Date.now") == 0) return tsp_date_new(tsp_date_now_ms(), false);
  if (strcmp(name, "Date.utc") == 0) return tsp_date_new(tsp_date_now_ms(), true);
  if (strcmp(name, "Date.timestamp") == 0) return tsp_int((int64_t)tsp_date_now_ms());
  if (strcmp(name, "Date.fromTimestamp") == 0) {
    if (argc == 0 || args[0].tag != TSP_VAL_INT) {
      tsp_trap("Date.fromTimestamp expects an Int");
    }
    return tsp_date_new((double)args[0].as.i, false);
  }
  if (strcmp(name, "Date.parse") == 0) return tsp_date_parse_call(argc, args);
  if (strcmp(name, "Date.create") == 0) return tsp_date_create_call(argc, args);
  tsp_trapf("unknown Date builtin: %s", name);
}

static void tsp_date_format_iso(double milliseconds, char *out, size_t capacity) {
  if (capacity == 0) return;
  TspRtBytes bytes = {0};
  TspRtStatus status = tsp_rt_date_format_iso(milliseconds, &bytes);
  if (status != TSP_RT_OK) {
    snprintf(out, capacity, "Invalid Date");
    return;
  }
  size_t used = bytes.len < capacity - 1u ? bytes.len : capacity - 1u;
  if (used > 0) memcpy(out, bytes.data, used);
  out[used] = '\0';
  tsp_rt_free_bytes(bytes.data, bytes.len);
}

static TspValue tsp_date_derive_promise(int64_t year, int64_t month_index, int64_t day,
                                        int64_t hour, int64_t minute, int64_t second,
                                        int64_t millisecond, bool utc) {
  bool valid = false;
  double millis = tsp_date_from_parts_ffi(year, month_index, day, hour, minute,
                                           second, millisecond, utc, 0, &valid);
  if (!valid) return tsp_date_rejected("Date: invalid calendar date");
  return tsp_date_resolved(tsp_date_new(millis, utc));
}

static TspValue tsp_date_checked_timestamp(double milliseconds) {
  int64_t value = 0;
  if (tsp_rt_date_timestamp(milliseconds, &value) != TSP_RT_OK) {
    tsp_trap("Date timestamp is outside the Int range");
  }
  return tsp_int(value);
}

static TspValue tsp_date_method(TspValue receiver, const char *name, uint32_t argc,
                         TspValue *args) {
  double milliseconds = tsp_date_value(receiver);
  bool utc = ((TspDate *)receiver.as.obj)->utc;
  if (strcmp(name, "getTimestamp") == 0 || strcmp(name, "hashCode") == 0) {
    return tsp_date_checked_timestamp(milliseconds);
  }
  if (strcmp(name, "toString") == 0 || strcmp(name, "toIsoString") == 0) {
    char buffer[64];
    tsp_date_format_iso(milliseconds, buffer, sizeof buffer);
    if (strcmp(buffer, "Invalid Date") == 0) tsp_trap("invalid Date");
    return tsp_str_from_cstr(buffer);
  }
  if (strcmp(name, "toUtc") == 0 || strcmp(name, "toLocal") == 0) {
    return tsp_date_new(milliseconds, strcmp(name, "toUtc") == 0);
  }
  if (strcmp(name, "addMilliseconds") == 0) {
    return tsp_date_new(milliseconds + (double)tsp_date_int_arg(
        argc > 0 ? args[0] : tsp_undefined(), "addMilliseconds"), utc);
  }
  if (strcmp(name, "equals") == 0) {
    return tsp_bool(argc > 0 && tsp_is_obj_kind(args[0], TSP_OBJ_DATE) &&
                    tsp_date_value(args[0]) == milliseconds);
  }
  if (strcmp(name, "compareTo") == 0) {
    if (argc == 0 || !tsp_is_obj_kind(args[0], TSP_OBJ_DATE)) {
      tsp_trap("compareTo expects a Date");
    }
    double other = tsp_date_value(args[0]);
    uint32_t tag = milliseconds < other ? 0u : milliseconds > other ? 2u : 1u;
    return tsp_enum_new(&tsp_std_ordering_meta, tag, 0u, NULL);
  }
  int64_t parts[8] = {0};
  TspRtStatus status = tsp_rt_date_components(
      milliseconds, utc, tsp_date_host_local_components, parts);
  if (status != TSP_RT_OK) tsp_trap("invalid Date");
  if (strcmp(name, "getTimezoneOffsetMinutes") == 0) {
    int64_t local[8] = {0};
    int64_t utc_parts[8] = {0};
    TspRtStatus local_status = tsp_rt_date_components(
        milliseconds, false, tsp_date_host_local_components, local);
    TspRtStatus utc_status =
        tsp_rt_date_components(milliseconds, true, NULL, utc_parts);
    if (local_status != TSP_RT_OK || utc_status != TSP_RT_OK) {
      tsp_trap("invalid Date");
    }
    double local_as_utc = 0.0;
    TspRtStatus local_parts_status = tsp_rt_date_from_parts(
        local[0], (int32_t)local[1], (int32_t)local[2], (int32_t)local[4],
        (int32_t)local[5], (int32_t)local[6], (int32_t)local[7], true, 0,
        NULL, &local_as_utc);
    double utc_instant = 0.0;
    status = tsp_rt_date_from_parts(
        utc_parts[0], (int32_t)utc_parts[1], (int32_t)utc_parts[2],
        (int32_t)utc_parts[4], (int32_t)utc_parts[5], (int32_t)utc_parts[6],
        (int32_t)utc_parts[7], true, 0, NULL, &utc_instant);
    if (local_parts_status != TSP_RT_OK || status != TSP_RT_OK) {
      tsp_trap("invalid Date");
    }
    return tsp_int((int64_t)((utc_instant - local_as_utc) / 60000.0));
  }
  if (strcmp(name, "getYear") == 0) return tsp_int(parts[0]);
  if (strcmp(name, "getMonth") == 0)
    return tsp_enum_new(&tsp_std_month_meta, (uint32_t)parts[1], 0u, NULL);
  if (strcmp(name, "getDay") == 0) return tsp_int(parts[2]);
  if (strcmp(name, "getWeekday") == 0) {
    uint32_t index = parts[3] == 0 ? 6u : (uint32_t)(parts[3] - 1);
    return tsp_enum_new(&tsp_std_weekday_meta, index, 0u, NULL);
  }
  if (strcmp(name, "getHour") == 0) return tsp_int(parts[4]);
  if (strcmp(name, "getMinute") == 0) return tsp_int(parts[5]);
  if (strcmp(name, "getSecond") == 0) return tsp_int(parts[6]);
  if (strcmp(name, "getMillisecond") == 0) return tsp_int(parts[7]);
  const char *replacements[] = {"withYear", "withMonth", "withDay", "withHour",
                                "withMinute", "withSecond", "withMillisecond"};
  int replacement = -1;
  for (int i = 0; i < 7; i++) {
    if (strcmp(name, replacements[i]) == 0) replacement = i;
  }
  if (replacement >= 0) {
    if (argc == 0) tsp_trap("Date.with* expects an argument");
    if (replacement == 1) {
      parts[1] = tsp_date_month_index(args[0], "withMonth");
    } else {
      /* Layout is {year, month, day, weekday, hour, ...}: fields from day on
       * skip the weekday slot at index 3. */
      int target = replacement <= 2 ? replacement : replacement + 1;
      parts[target] = tsp_date_int_arg(args[0], replacements[replacement]);
    }
    return tsp_date_derive_promise(parts[0], parts[1], parts[2], parts[4],
                                   parts[5], parts[6], parts[7], utc);
  }
  tsp_trapf("Date method not found: %s", name);
}
