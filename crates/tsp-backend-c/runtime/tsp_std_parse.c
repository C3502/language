/* Primitive static builtins, separate from core instance-method dispatch.
 * Int.parse and Float.parse produce Promises. */
#include "tsp_runtime.h"

TspValue tsp_primitive_builtin(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Int.getMinValue") == 0) {
    return tsp_int(INT64_MIN);
  }
  if (strcmp(name, "Int.getMaxValue") == 0) {
    return tsp_int(INT64_MAX);
  }
  if (strcmp(name, "Float.getEpsilon") == 0) {
    return tsp_float(DBL_EPSILON);
  }
  if (strcmp(name, "Float.getMinValue") == 0) {
    return tsp_float(tsp_rt_float_min_value());
  }
  if (strcmp(name, "Float.getMaxValue") == 0) {
    return tsp_float(DBL_MAX);
  }
  if (strcmp(name, "Float.getNaN") == 0) {
    return tsp_float(NAN);
  }
  if (strcmp(name, "Float.getPositiveInfinity") == 0) {
    return tsp_float(INFINITY);
  }
  if (strcmp(name, "Float.getNegativeInfinity") == 0) {
    return tsp_float(-INFINITY);
  }
  if (strcmp(name, "Error") == 0 ||
      strcmp(name, "Error.constructor") == 0) {
    return tsp_std_error_create(argc, args);
  }
  if (strcmp(name, "String") == 0) {
    return tsp_to_string(argc > 0 ? args[0] : tsp_undefined());
  }
  if (strcmp(name, "Boolean") == 0) {
    return tsp_bool(tsp_truthy(argc > 0 ? args[0] : tsp_undefined()));
  }
  if (strcmp(name, "Int") == 0) {
    if (argc == 0) {
      return tsp_int(0);
    }
    if (args[0].tag == TSP_VAL_INT) {
      return args[0];
    }
    if (args[0].tag == TSP_VAL_FLOAT) {
      return tsp_int((int64_t)args[0].as.f);
    }
    if (args[0].tag == TSP_VAL_BOOL) {
      return tsp_int(args[0].as.b ? 1 : 0);
    }
    tsp_trap("cannot convert value to Int");
  }
  if (strcmp(name, "Float") == 0) {
    if (argc == 0) {
      return tsp_float(0.0);
    }
    if (args[0].tag == TSP_VAL_FLOAT) {
      return args[0];
    }
    if (args[0].tag == TSP_VAL_INT) {
      return tsp_float((double)args[0].as.i);
    }
    tsp_trap("cannot convert value to Float");
  }
  if (strcmp(name, "Int.parse") == 0) {
    return tsp_std_int_parse(argc, args);
  }
  if (strcmp(name, "Float.parse") == 0) {
    return tsp_std_float_parse(argc, args);
  }
  if (strcmp(name, "String.fromCharCode") == 0) {
    return tsp_std_string_from_char_codes(argc, args);
  }
  if (strcmp(name, "String.fromCodePoint") == 0) {
    return tsp_std_string_from_code_points(argc, args);
  }
  if (strcmp(name, "Array.from") == 0) {
    if (argc == 0) {
      return tsp_array_new(0u, NULL);
    }
    return tsp_iterable_to_array(args[0]);
  }
  tsp_trapf("unknown standard library builtin: %s", name);
}

static void tsp_std_units_push(uint16_t **units, size_t *length,
                               size_t *capacity, uint16_t unit) {
  if (*length == *capacity) {
    size_t next = *capacity == 0 ? 16u : tsp_size_mul(*capacity, 2u);
    uint16_t *grown = (uint16_t *)tsp_buf_realloc_atomic_accounted(
        *units, tsp_size_mul(*capacity, sizeof(uint16_t)),
        tsp_size_mul(next, sizeof(uint16_t)));
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    *units = grown;
    *capacity = next;
  }
  (*units)[(*length)++] = unit;
}

TspValue tsp_std_string_from_char_codes(uint32_t argc, TspValue *args) {
  uint16_t *units = NULL;
  size_t length = 0;
  size_t capacity = 0;
  for (uint32_t i = 0; i < argc; i++) {
    if (args[i].tag != TSP_VAL_INT) {
      tsp_buf_free_atomic_accounted(
          units, tsp_size_mul(capacity, sizeof(uint16_t)));
      tsp_trap("String.fromCharCode expects Int arguments");
    }
    tsp_std_units_push(&units, &length, &capacity,
                       (uint16_t)((uint64_t)args[i].as.i & 0xFFFFu));
  }
  TspValue result = tsp_str_from_utf16_units(units, length);
  tsp_buf_free_atomic_accounted(
      units, tsp_size_mul(capacity, sizeof(uint16_t)));
  return result;
}

TspValue tsp_std_string_from_code_points(uint32_t argc,
                                                TspValue *args) {
  uint16_t *units = NULL;
  size_t length = 0;
  size_t capacity = 0;
  for (uint32_t i = 0; i < argc; i++) {
    if (args[i].tag != TSP_VAL_INT) {
      tsp_buf_free_atomic_accounted(
          units, tsp_size_mul(capacity, sizeof(uint16_t)));
      tsp_trap("String.fromCodePoint expects Int arguments");
    }
    int64_t code = args[i].as.i;
    if (code < 0 || code > 0x10FFFF) {
      tsp_buf_free_atomic_accounted(
          units, tsp_size_mul(capacity, sizeof(uint16_t)));
      tsp_trap("invalid code point");
    }
    if (code >= 0x10000) {
      uint32_t value = (uint32_t)(code - 0x10000);
      tsp_std_units_push(&units, &length, &capacity,
                         (uint16_t)(0xD800u + (value >> 10)));
      tsp_std_units_push(&units, &length, &capacity,
                         (uint16_t)(0xDC00u + (value & 0x3FFu)));
    } else {
      tsp_std_units_push(&units, &length, &capacity, (uint16_t)code);
    }
  }
  TspValue result = tsp_str_from_utf16_units(units, length);
  tsp_buf_free_atomic_accounted(
      units, tsp_size_mul(capacity, sizeof(uint16_t)));
  return result;
}

static TspValue tsp_std_parse_resolved(TspValue value) {
  TspValue roots[2] = {value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[1] = tsp_promise_resolved(roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_std_parse_rejected(const char *message) {
  TspValue roots[2] = {tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  roots[0] = tsp_std_error_new("Error", message);
  roots[1] = tsp_promise_rejected(roots[0]);
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

TspValue tsp_std_int_parse(uint32_t argc, TspValue *args) {
  TspValue text = argc > 0 ? args[0] : tsp_undefined();
  int64_t radix = 10;
  if (argc > 1) {
    if (args[1].tag != TSP_VAL_INT) {
      tsp_trap("radix must be an Int");
    }
    radix = args[1].as.i;
  }
  if (radix < 2 || radix > 36) {
    tsp_trap("radix out of range 2..36");
  }
  if (!tsp_is_obj_kind(text, TSP_OBJ_STRING)) {
    return tsp_std_parse_rejected("Int.parse expects a String");
  }
  TspString *string = (TspString *)text.as.obj;
  int64_t parsed = 0;
  TspRtStatus status = tsp_rt_int_parse(
      (const uint8_t *)string->bytes, string->byte_len, radix, &parsed);
  if (status != TSP_RT_OK) {
    return tsp_std_parse_rejected("invalid Int text");
  }
  return tsp_std_parse_resolved(tsp_int(parsed));
}

TspValue tsp_std_float_parse(uint32_t argc, TspValue *args) {
  TspValue text = argc > 0 ? args[0] : tsp_undefined();
  if (!tsp_is_obj_kind(text, TSP_OBJ_STRING)) {
    return tsp_std_parse_rejected("Float.parse expects a String");
  }
  TspString *string = (TspString *)text.as.obj;
  double parsed = 0.0;
  TspRtStatus status = tsp_rt_float_parse(
      (const uint8_t *)string->bytes, string->byte_len, &parsed);
  if (status != TSP_RT_OK) {
    return tsp_std_parse_rejected("invalid Float text");
  }
  return tsp_std_parse_resolved(tsp_float(parsed));
}
