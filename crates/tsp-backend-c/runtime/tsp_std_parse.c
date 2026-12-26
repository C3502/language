/*
 * Standard library numeric/string conversions: String.fromCharCode,
 * String.fromCodePoint, Int.parse, and Float.parse.
 */

#include "tsp_runtime.h"
#include <errno.h>

static void tsp_std_units_push(uint16_t **units, size_t *length,
                               size_t *capacity, uint16_t unit) {
  if (*length == *capacity) {
    size_t next = *capacity == 0 ? 16u : *capacity * 2u;
    uint16_t *grown = (uint16_t *)realloc(*units, next * sizeof(uint16_t));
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
      free(units);
      tsp_trap("String.fromCharCode expects Int arguments");
    }
    tsp_std_units_push(&units, &length, &capacity,
                       (uint16_t)((uint64_t)args[i].as.i & 0xFFFFu));
  }
  TspValue result = tsp_str_from_utf16_units(units, length);
  free(units);
  return result;
}

TspValue tsp_std_string_from_code_points(uint32_t argc,
                                                TspValue *args) {
  uint16_t *units = NULL;
  size_t length = 0;
  size_t capacity = 0;
  for (uint32_t i = 0; i < argc; i++) {
    if (args[i].tag != TSP_VAL_INT) {
      free(units);
      tsp_trap("String.fromCodePoint expects Int arguments");
    }
    int64_t code = args[i].as.i;
    if (code < 0 || code > 0x10FFFF) {
      free(units);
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
  free(units);
  return result;
}

static bool tsp_std_parse_int_text(TspValue value, char **out) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_STRING)) {
    return false;
  }
  TspString *string = (TspString *)value.as.obj;
  char *copy = (char *)malloc(string->byte_len + 1u);
  if (copy == NULL) {
    tsp_trap("out of memory");
  }
  memcpy(copy, string->bytes, string->byte_len);
  copy[string->byte_len] = '\0';
  *out = copy;
  return true;
}

TspValue tsp_std_int_parse(uint32_t argc, TspValue *args) {
  TspValue text_value = argc > 0 ? args[0] : tsp_undefined();
  int64_t radix = 10;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    radix = args[1].as.i;
  }
  if (radix < 2 || radix > 36) {
    return tsp_promise_rejected(tsp_std_error_new("Error", "invalid radix"));
  }
  char *copy = NULL;
  if (!tsp_std_parse_int_text(text_value, &copy)) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Int.parse expects a String"));
  }
  char *start = copy;
  while (*start == ' ' || *start == '\t' || *start == '\n' ||
         *start == '\r') {
    start++;
  }
  errno = 0;
  char *end = NULL;
  long long parsed = strtoll(start, &end, (int)radix);
  while (end != NULL && (*end == ' ' || *end == '\t' || *end == '\n' ||
                         *end == '\r')) {
    end++;
  }
  bool valid = end != start && end != NULL && *end == '\0' &&
               errno != ERANGE;
  free(copy);
  if (!valid) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "invalid Int text"));
  }
  return tsp_promise_resolved(tsp_int((int64_t)parsed));
}

TspValue tsp_std_float_parse(uint32_t argc, TspValue *args) {
  TspValue text_value = argc > 0 ? args[0] : tsp_undefined();
  char *copy = NULL;
  if (!tsp_std_parse_int_text(text_value, &copy)) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "Float.parse expects a String"));
  }
  char *start = copy;
  while (*start == ' ' || *start == '\t' || *start == '\n' ||
         *start == '\r') {
    start++;
  }
  errno = 0;
  char *end = NULL;
  double parsed = strtod(start, &end);
  while (end != NULL && (*end == ' ' || *end == '\t' || *end == '\n' ||
                         *end == '\r')) {
    end++;
  }
  bool valid = end != start && end != NULL && *end == '\0' && errno != ERANGE;
  free(copy);
  if (!valid) {
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "invalid Float text"));
  }
  return tsp_promise_resolved(tsp_float(parsed));
}
