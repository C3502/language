/*
 * Standard library String prototype helpers and Int radix formatting,
 * dispatched from tsp_std.c.
 */

#include "tsp_runtime.h"

static TspValue tsp_std_int_to_string_radix(int64_t value, int radix) {
  if (radix < 2 || radix > 36) {
    tsp_trap("radix out of range");
  }
  static const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
  char buffer[80];
  size_t index = sizeof buffer;
  bool negative = value < 0;
  uint64_t magnitude =
      negative ? (uint64_t)(-(value + 1)) + 1u : (uint64_t)value;
  if (magnitude == 0) {
    buffer[--index] = '0';
  }
  while (magnitude > 0) {
    buffer[--index] = digits[magnitude % (uint64_t)radix];
    magnitude /= (uint64_t)radix;
  }
  if (negative) {
    buffer[--index] = '-';
  }
  return tsp_str_from_literal(buffer + index, sizeof buffer - index);
}

static TspValue tsp_std_string_slice(TspValue string_value, uint32_t argc,
                                     TspValue *args) {
  TspString *string = (TspString *)string_value.as.obj;
  int64_t length = (int64_t)string->length;
  int64_t start = 0;
  int64_t end = length;
  if (argc > 0 && args[0].tag == TSP_VAL_INT) {
    start = args[0].as.i;
  }
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    end = args[1].as.i;
  }
  return tsp_str_slice_units(string_value, start, end);
}

static TspValue tsp_std_string_substring(TspValue string_value, uint32_t argc,
                                         TspValue *args) {
  TspString *string = (TspString *)string_value.as.obj;
  int64_t length = (int64_t)string->length;
  int64_t start = 0;
  int64_t end = length;
  if (argc > 0 && args[0].tag == TSP_VAL_INT) {
    start = args[0].as.i;
  }
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    end = args[1].as.i;
  }
  if (start < 0) {
    start = 0;
  }
  if (start > length) {
    start = length;
  }
  if (end < 0) {
    end = 0;
  }
  if (end > length) {
    end = length;
  }
  if (start > end) {
    int64_t swap = start;
    start = end;
    end = swap;
  }
  return tsp_str_slice_units(string_value, start, end);
}

static bool tsp_std_units_find(const uint16_t *haystack, size_t haystack_len,
                               const uint16_t *needle, size_t needle_len,
                               size_t start, size_t *out_index) {
  if (needle_len == 0) {
    *out_index = start <= haystack_len ? start : haystack_len;
    return true;
  }
  if (start > haystack_len || needle_len > haystack_len - start) {
    return false;
  }
  for (size_t i = start; i + needle_len <= haystack_len; i++) {
    if (haystack[i] == needle[0] &&
        (needle_len == 1 ||
         memcmp(haystack + i, needle, needle_len * sizeof(uint16_t)) == 0)) {
      *out_index = i;
      return true;
    }
  }
  return false;
}

static int64_t tsp_std_clamp_unit_position(int64_t position, size_t length) {
  if (position < 0) {
    return 0;
  }
  if (position > (int64_t)length) {
    return (int64_t)length;
  }
  return position;
}

static TspValue tsp_std_string_index_of(TspValue object, uint32_t argc,
                                        TspValue *args, bool last) {
  size_t haystack_len = 0;
  size_t needle_len = 0;
  uint16_t *haystack = tsp_str_to_utf16_units(object, &haystack_len);
  uint16_t *needle = tsp_str_to_utf16_units(args[0], &needle_len);
  int64_t position = last ? (int64_t)haystack_len : 0;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    position = args[1].as.i;
  }
  position = tsp_std_clamp_unit_position(position, haystack_len);
  int64_t result = -1;
  if (needle_len == 0) {
    result = position;
  } else if (!last) {
    size_t found = 0;
    if (tsp_std_units_find(haystack, haystack_len, needle, needle_len,
                           (size_t)position, &found)) {
      result = (int64_t)found;
    }
  } else if (needle_len <= haystack_len) {
    size_t latest = haystack_len - needle_len;
    size_t candidate = (size_t)position < latest ? (size_t)position : latest;
    for (size_t i = candidate + 1u; i > 0; i--) {
      size_t probe = i - 1u;
      if (memcmp(haystack + probe, needle,
                 needle_len * sizeof(uint16_t)) == 0) {
        result = (int64_t)probe;
        break;
      }
    }
  }
  free(haystack);
  free(needle);
  return tsp_int(result);
}

static TspValue tsp_std_string_starts_with(TspValue object, uint32_t argc,
                                           TspValue *args, bool ends) {
  size_t haystack_len = 0;
  size_t needle_len = 0;
  uint16_t *haystack = tsp_str_to_utf16_units(object, &haystack_len);
  uint16_t *needle = tsp_str_to_utf16_units(args[0], &needle_len);
  int64_t position = ends ? (int64_t)haystack_len : 0;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    position = args[1].as.i;
  }
  position = tsp_std_clamp_unit_position(position, haystack_len);
  bool matches = false;
  if (!ends) {
    if ((size_t)position + needle_len <= haystack_len) {
      matches =
          needle_len == 0 ||
          memcmp(haystack + position, needle,
                 needle_len * sizeof(uint16_t)) == 0;
    }
  } else if (needle_len <= (size_t)position) {
    matches =
        needle_len == 0 ||
        memcmp(haystack + ((size_t)position - needle_len), needle,
               needle_len * sizeof(uint16_t)) == 0;
  }
  free(haystack);
  free(needle);
  return tsp_bool(matches);
}

static TspValue tsp_std_string_case(TspValue string_value, bool upper) {
  TspString *string = (TspString *)string_value.as.obj;
  TspString *result =
      (TspString *)tsp_alloc(sizeof(TspString) + string->byte_len + 1);
  tsp_gc_account_bytes(string->byte_len);
  result->header.kind = TSP_OBJ_STRING;
  result->header.type_id = 0;
  result->byte_len = string->byte_len;
  result->length = string->length;
  for (size_t i = 0; i < string->byte_len; i++) {
    char ch = string->bytes[i];
    if (upper && ch >= 'a' && ch <= 'z') {
      ch = (char)(ch - 'a' + 'A');
    } else if (!upper && ch >= 'A' && ch <= 'Z') {
      ch = (char)(ch - 'A' + 'a');
    }
    result->bytes[i] = ch;
  }
  result->bytes[string->byte_len] = '\0';
  return tsp_obj(&result->header);
}

TspValue tsp_std_string_method(TspValue object, const char *name,
                                      uint32_t argc, TspValue *args) {
  TspString *string = (TspString *)object.as.obj;
  if (strcmp(name, "toString") == 0) {
    return object;
  }
  if (strcmp(name, "equals") == 0 && argc > 0) {
    return tsp_bool(tsp_str_eq(object, args[0]));
  }
  if (strcmp(name, "hashCode") == 0) {
    uint64_t hash = tsp_string_hash_bytes(string->bytes, string->byte_len);
    int64_t code = 0;
    memcpy(&code, &hash, sizeof code);
    return tsp_int(code);
  }
  if (strcmp(name, "iterator") == 0) {
    return tsp_iterator_new(object);
  }
  if (strcmp(name, "charAt") == 0) {
    int64_t index = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      index = args[0].as.i;
    }
    if (index < 0 || (size_t)index >= string->length) {
      return tsp_str_from_cstr("");
    }
    return tsp_str_index(object, tsp_int(index));
  }
  if (strcmp(name, "charCodeAt") == 0) {
    int64_t index = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      index = args[0].as.i;
    }
    uint32_t unit = 0;
    if (!tsp_str_char_code_at(object, index, &unit)) {
      return tsp_undefined();
    }
    return tsp_int((int64_t)unit);
  }
  if (strcmp(name, "codePointAt") == 0) {
    int64_t index = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      index = args[0].as.i;
    }
    uint32_t code_point = 0;
    if (!tsp_str_code_point_at(object, index, &code_point)) {
      return tsp_undefined();
    }
    return tsp_int((int64_t)code_point);
  }
  if (strcmp(name, "at") == 0) {
    int64_t index = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      index = args[0].as.i;
    }
    if (index < 0) {
      index = (int64_t)string->length + index;
    }
    if (index < 0 || (size_t)index >= string->length) {
      return tsp_undefined();
    }
    return tsp_str_index(object, tsp_int(index));
  }
  if (strcmp(name, "concat") == 0) {
    TspValue result = object;
    TspValue roots[2] = {object, tsp_undefined()};
    TspRootFrame frame;
    tsp_gc_push_roots(&frame, roots, 2);
    for (uint32_t i = 0; i < argc; i++) {
      roots[1] = tsp_to_string(args[i]);
      result = tsp_str_concat(roots[0], roots[1]);
      roots[0] = result;
    }
    tsp_gc_pop_roots(&frame);
    return result;
  }
  if (strcmp(name, "slice") == 0) {
    return tsp_std_string_slice(object, argc, args);
  }
  if (strcmp(name, "substring") == 0) {
    return tsp_std_string_substring(object, argc, args);
  }
  if (strcmp(name, "toUpperCase") == 0) {
    return tsp_std_string_case(object, true);
  }
  if (strcmp(name, "toLowerCase") == 0) {
    return tsp_std_string_case(object, false);
  }
  if (strcmp(name, "trim") == 0) {
    size_t start = 0;
    size_t end = string->byte_len;
    while (start < end && (string->bytes[start] == ' ' ||
                           string->bytes[start] == '\t' ||
                           string->bytes[start] == '\n' ||
                           string->bytes[start] == '\r')) {
      start++;
    }
    while (end > start && (string->bytes[end - 1] == ' ' ||
                           string->bytes[end - 1] == '\t' ||
                           string->bytes[end - 1] == '\n' ||
                           string->bytes[end - 1] == '\r')) {
      end--;
    }
    return tsp_str_from_literal(string->bytes + start, end - start);
  }
  if (strcmp(name, "includes") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    size_t haystack_len = 0;
    size_t needle_len = 0;
    uint16_t *haystack = tsp_str_to_utf16_units(object, &haystack_len);
    uint16_t *needle = tsp_str_to_utf16_units(args[0], &needle_len);
    int64_t position = 0;
    if (argc > 1 && args[1].tag == TSP_VAL_INT) {
      position = tsp_std_clamp_unit_position(args[1].as.i, haystack_len);
    }
    size_t found = 0;
    bool present =
        tsp_std_units_find(haystack, haystack_len, needle, needle_len,
                           (size_t)position, &found);
    free(haystack);
    free(needle);
    return tsp_bool(present);
  }
  if (strcmp(name, "indexOf") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    return tsp_std_string_index_of(object, argc, args, false);
  }
  if (strcmp(name, "lastIndexOf") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    return tsp_std_string_index_of(object, argc, args, true);
  }
  if (strcmp(name, "startsWith") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    return tsp_std_string_starts_with(object, argc, args, false);
  }
  if (strcmp(name, "endsWith") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    return tsp_std_string_starts_with(object, argc, args, true);
  }
  if (strcmp(name, "repeat") == 0 && argc > 0 &&
      args[0].tag == TSP_VAL_INT) {
    if (args[0].as.i < 0) {
      tsp_trap("repeat count must be non-negative");
    }
    uint64_t count = (uint64_t)args[0].as.i;
    if (count == 0 || string->byte_len == 0) {
      return tsp_str_from_cstr("");
    }
    if (count > 1000000u / (string->byte_len + 1u)) {
      tsp_trap("repeat result is too large");
    }
    size_t total = string->byte_len * (size_t)count;
    char *buffer = (char *)malloc(total + 1);
    if (buffer == NULL) {
      tsp_trap("out of memory");
    }
    for (size_t i = 0; i < (size_t)count; i++) {
      memcpy(buffer + i * string->byte_len, string->bytes, string->byte_len);
    }
    buffer[total] = '\0';
    TspValue result = tsp_str_from_literal(buffer, total);
    free(buffer);
    return result;
  }
  tsp_trapf("method not found: %s", name);
}
