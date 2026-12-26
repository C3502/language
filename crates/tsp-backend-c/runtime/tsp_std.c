/* Primitive and optional object instance method routing. */
#include "tsp_runtime.h"

static const char *const tsp_ordering_variants[] = {
    "Less", "Equal", "Greater", "Unordered"};
const TspEnumMeta tsp_std_ordering_meta = {
    .name = "Ordering", .type_id = 0xFFFFFFD0u,
    .variant_names = tsp_ordering_variants, .variant_count = 4u};

/* Optional modules register their methods at construction time, keeping
 * their archive members out of executables that only use core values. */
static TspMethodHook tsp_date_dispatch;
static TspMethodHook tsp_regexp_dispatch;
static TspMethodHook tsp_timers_dispatch;
static TspMethodHook tsp_promise_dispatch;

void tsp_install_date_method(TspMethodHook hook) { tsp_date_dispatch = hook; }
void tsp_install_regexp_method(TspMethodHook hook) { tsp_regexp_dispatch = hook; }
void tsp_install_timers_method(TspMethodHook hook) { tsp_timers_dispatch = hook; }
void tsp_install_promise_method(TspMethodHook hook) { tsp_promise_dispatch = hook; }

static TspValue tsp_call_method_hook(TspMethodHook hook, TspValue object,
                                     const char *name, uint32_t argc,
                                     TspValue *args) {
  if (hook == NULL) tsp_trapf("optional method dispatch not installed: %s", name);
  return hook(object, name, argc, args);
}

TspValue tsp_call_primitive_method(TspValue object, const char *name,
                                   uint32_t argc, TspValue *args) {
  if (object.tag == TSP_VAL_INT) {
    if (strcmp(name, "hashCode") == 0) {
      return object;
    }
    if (strcmp(name, "toString") == 0) {
      if (argc > 0 && args[0].tag == TSP_VAL_INT && args[0].as.i != 10) {
        return tsp_std_int_to_string_radix(object.as.i, args[0].as.i);
      }
      char buffer[64];
      snprintf(buffer, sizeof buffer, "%" PRId64, object.as.i);
      return tsp_str_from_cstr(buffer);
    }
    if (strcmp(name, "toFloat") == 0) {
      return tsp_float((double)object.as.i);
    }
    if (strcmp(name, "toInt8") == 0 || strcmp(name, "toInt16") == 0 ||
        strcmp(name, "toInt32") == 0 || strcmp(name, "toUInt8") == 0 ||
        strcmp(name, "toUInt16") == 0 || strcmp(name, "toUInt32") == 0 ||
        strcmp(name, "toUInt64") == 0) {
      int64_t value = object.as.i;
      int64_t minimum = INT64_MIN;
      int64_t maximum = INT64_MAX;
      if (strcmp(name, "toInt8") == 0) {
        minimum = -128;
        maximum = 127;
      } else if (strcmp(name, "toInt16") == 0) {
        minimum = -32768;
        maximum = 32767;
      } else if (strcmp(name, "toInt32") == 0) {
        minimum = INT32_MIN;
        maximum = INT32_MAX;
      } else if (strcmp(name, "toUInt8") == 0) {
        minimum = 0;
        maximum = 255;
      } else if (strcmp(name, "toUInt16") == 0) {
        minimum = 0;
        maximum = 65535;
      } else if (strcmp(name, "toUInt32") == 0) {
        minimum = 0;
        maximum = UINT32_MAX;
      } else {
        minimum = 0;
        maximum = INT64_MAX;
      }
      if (value < minimum || value > maximum) {
        tsp_trap("integer narrowing overflow");
      }
      return tsp_int(value);
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
    }
    if (strcmp(name, "compareTo") == 0 && argc > 0 &&
        args[0].tag == TSP_VAL_INT) {
      uint32_t tag = object.as.i < args[0].as.i ? 0u
                     : object.as.i > args[0].as.i ? 2u : 1u;
      return tsp_enum_new(&tsp_std_ordering_meta, tag, 0u, NULL);
    }
  }
  if (object.tag == TSP_VAL_FLOAT) {
    double value = object.as.f;
    if (strcmp(name, "hashCode") == 0) {
      return tsp_int(tsp_float_hash_code(value));
    }
    if (strcmp(name, "toString") == 0) {
      if (argc > 0 && args[0].tag == TSP_VAL_INT) {
        int64_t radix = args[0].as.i;
        if (radix < 2 || radix > 36) {
          tsp_trap("toString radix out of range");
        }
        TspRtBytes encoded = {0};
        TspRtStatus status =
            tsp_rt_float_to_radix(value, (int32_t)radix, &encoded);
        return tsp_rt_string_result(status, encoded, "Float.toString");
      }
      return tsp_to_string(object);
    }
    if (strcmp(name, "isFinite") == 0) {
      return tsp_bool(isfinite(value));
    }
    if (strcmp(name, "isNaN") == 0) {
      return tsp_bool(isnan(value));
    }
    if (strcmp(name, "isInteger") == 0) {
      return tsp_bool(isfinite(value) && trunc(value) == value);
    }
    if (strcmp(name, "toInt") == 0) {
      if (!isfinite(value) || value < -9223372036854775808.0 ||
          value >= 9223372036854775808.0) {
        tsp_trap("float to Int conversion out of range");
      }
      return tsp_int((int64_t)value);
    }
    if (strcmp(name, "toFixed") == 0) {
      int64_t digits = 0;
      if (argc > 0 && args[0].tag == TSP_VAL_INT) {
        digits = args[0].as.i;
      }
      if (digits < 0 || digits > 100) {
        tsp_trap("toFixed digits out of range");
      }
      TspRtBytes encoded = {0};
      TspRtStatus status =
          tsp_rt_float_to_fixed(value, (int32_t)digits, &encoded);
      return tsp_rt_string_result(status, encoded, "Float.toFixed");
    }
    if (strcmp(name, "toExponential") == 0) {
      int64_t digits = -1;
      if (argc > 0 && args[0].tag == TSP_VAL_INT) {
        digits = args[0].as.i;
      }
      if (digits < -1 || digits > 100) {
        tsp_trap("toExponential digits out of range");
      }
      TspRtBytes encoded = {0};
      TspRtStatus status = tsp_rt_float_to_exponential(
          value, (int32_t)digits, &encoded);
      return tsp_rt_string_result(status, encoded, "Float.toExponential");
    }
    if (strcmp(name, "toPrecision") == 0) {
      int64_t precision = -1;
      if (argc > 0 && args[0].tag == TSP_VAL_INT) {
        precision = args[0].as.i;
      }
      if (precision == 0 || precision < -1 || precision > 100) {
        tsp_trap("toPrecision precision out of range");
      }
      TspRtBytes encoded = {0};
      TspRtStatus status =
          tsp_rt_float_to_precision(value, (int32_t)precision, &encoded);
      return tsp_rt_string_result(status, encoded, "Float.toPrecision");
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
    }
    if (strcmp(name, "compareTo") == 0 && argc > 0 &&
        args[0].tag == TSP_VAL_FLOAT) {
      double other = args[0].as.f;
      uint32_t tag = isnan(value) || isnan(other) ? 3u
                     : value < other ? 0u : value > other ? 2u : 1u;
      return tsp_enum_new(&tsp_std_ordering_meta, tag, 0u, NULL);
    }
  }
  if (object.tag == TSP_VAL_BOOL) {
    if (strcmp(name, "hashCode") == 0) {
      return tsp_int(object.as.b ? 1 : 0);
    }
    if (strcmp(name, "toString") == 0) {
      return tsp_str_from_cstr(object.as.b ? "true" : "false");
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_DATE)) {
    return tsp_call_method_hook(tsp_date_dispatch, object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_STRING)) {
    return tsp_std_string_method(object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY) ||
      tsp_is_obj_kind(object, TSP_OBJ_TUPLE) ||
      tsp_is_obj_kind(object, TSP_OBJ_MAP) ||
      tsp_is_obj_kind(object, TSP_OBJ_SET) ||
      tsp_is_obj_kind(object, TSP_OBJ_ITERATOR)) {
    return tsp_call_collection_method(object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_PROMISE)) {
    return tsp_call_method_hook(tsp_promise_dispatch, object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ABORT_CONTROLLER) ||
      tsp_is_obj_kind(object, TSP_OBJ_ABORT_SIGNAL) ||
      tsp_is_obj_kind(object, TSP_OBJ_TIMER) ||
      tsp_is_obj_kind(object, TSP_OBJ_ABORT_LISTENER)) {
    return tsp_call_method_hook(tsp_timers_dispatch, object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_REGEXP)) {
    return tsp_call_method_hook(tsp_regexp_dispatch, object, name, argc, args);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_GENERATOR)) {
    if (strcmp(name, "next") == 0) {
      return tsp_generator_next(object);
    }
    if (strcmp(name, "iterator") == 0) {
      return tsp_generator_iterator(object);
    }
    if (strcmp(name, "dispose") == 0) {
      return tsp_generator_dispose(object);
    }
    if (strcmp(name, "toString") == 0) {
      return tsp_to_string(object);
    }
    tsp_trap("generator method not found");
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ERROR)) {
    if (strcmp(name, "toString") == 0) {
      TspError *error = (TspError *)object.as.obj;
      TspValue roots[4] = {object, error->name, error->message,
                           tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 4);
      roots[1] = tsp_to_string(roots[1]);
      roots[2] = tsp_to_string(roots[2]);
      TspString *name_string = (TspString *)roots[1].as.obj;
      TspString *message_string = (TspString *)roots[2].as.obj;
      if (name_string->byte_len == 0) {
        TspValue result = roots[2];
        tsp_gc_pop_roots(&frame);
        return result;
      }
      if (message_string->byte_len == 0) {
        TspValue result = roots[1];
        tsp_gc_pop_roots(&frame);
        return result;
      }
      roots[3] = tsp_str_from_cstr(": ");
      roots[3] = tsp_str_concat(roots[1], roots[3]);
      TspValue result = tsp_str_concat(roots[3], roots[2]);
      tsp_gc_pop_roots(&frame);
      return result;
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ENUM)) {
    if (strcmp(name, "toString") == 0) {
      return tsp_to_string(object);
    }
  }
  tsp_trapf("method not found: %s", name);
}
