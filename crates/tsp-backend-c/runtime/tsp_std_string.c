/*
 * Standard library String prototype helpers and Int radix formatting,
 * dispatched from tsp_std.c.
 */

#include "tsp_runtime.h"

static bool tsp_std_string_callable(TspValue value) {
  return tsp_is_obj_kind(value, TSP_OBJ_CLOSURE) ||
         tsp_is_obj_kind(value, TSP_OBJ_BOUND_METHOD) ||
         tsp_is_obj_kind(value, TSP_OBJ_BUILTIN);
}

static bool tsp_std_units_find(const uint16_t *haystack, size_t haystack_len,
                               const uint16_t *needle, size_t needle_len,
                               size_t start, size_t *out_index);

static TspValue tsp_std_string_replace_literal_callback(TspValue object,
                                                         TspValue search_value,
                                                         TspValue callback,
                                                         bool all) {
  TspValue roots[6] = {object, search_value, callback, tsp_undefined(),
                       tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 6);
  size_t hay_len = 0, needle_len = 0, hay_cap = 0, needle_cap = 0;
  uint16_t *hay = tsp_str_to_utf16_units(roots[0], &hay_len, &hay_cap);
  uint16_t *needle = tsp_str_to_utf16_units(roots[1], &needle_len, &needle_cap);
  roots[3] = tsp_str_from_cstr("");
  size_t cursor = 0;
  bool replaced = false;
  for (;;) {
    size_t found = 0;
    if (!tsp_std_units_find(hay, hay_len, needle, needle_len, cursor, &found)) {
      break;
    }
    replaced = true;
    roots[4] = tsp_str_slice_units(roots[0], (int64_t)found,
                                   (int64_t)(found + needle_len));
    TspValue call_args[3] = {roots[4], tsp_int((int64_t)found), roots[0]};
    roots[5] = tsp_call_value(roots[2], 3u, call_args);
    if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      tsp_buf_free_atomic_accounted(hay, tsp_size_mul(hay_cap, sizeof(uint16_t)));
      tsp_buf_free_atomic_accounted(needle, tsp_size_mul(needle_cap, sizeof(uint16_t)));
      return tsp_undefined();
    }
    roots[5] = tsp_to_string(roots[5]);
    if (tsp_error_pending()) {
      tsp_gc_pop_roots(&frame);
      tsp_buf_free_atomic_accounted(hay, tsp_size_mul(hay_cap, sizeof(uint16_t)));
      tsp_buf_free_atomic_accounted(needle, tsp_size_mul(needle_cap, sizeof(uint16_t)));
      return tsp_undefined();
    }
    roots[4] = tsp_str_slice_units(roots[0], (int64_t)cursor, (int64_t)found);
    roots[3] = tsp_str_concat(roots[3], roots[4]);
    roots[3] = tsp_str_concat(roots[3], roots[5]);
    if (!all) {
      cursor = found + needle_len;
      break;
    }
    if (needle_len == 0) {
      if (found >= hay_len) break;
      roots[4] = tsp_str_slice_units(roots[0], (int64_t)found,
                                     (int64_t)(found + 1u));
      roots[3] = tsp_str_concat(roots[3], roots[4]);
      cursor = found + 1u;
    } else {
      cursor = found + needle_len;
    }
    /* Rebuild against the progressively transformed prefix/suffix. */
    if (needle_len != 0 && cursor >= hay_len) break;
  }
  tsp_buf_free_atomic_accounted(hay, tsp_size_mul(hay_cap, sizeof(uint16_t)));
  tsp_buf_free_atomic_accounted(needle, tsp_size_mul(needle_cap, sizeof(uint16_t)));
  if (replaced) {
    TspValue suffix = tsp_str_slice_units(roots[0], (int64_t)cursor, (int64_t)hay_len);
    roots[3] = tsp_str_concat(roots[3], suffix);
  }
  TspValue result = roots[3];
  tsp_gc_pop_roots(&frame);
  return replaced ? result : object;
}

TspValue tsp_std_int_to_string_radix(int64_t value, int64_t radix) {
  TspRtBytes encoded = {0};
  TspRtStatus status = tsp_rt_int_to_radix(value, radix, &encoded);
  return tsp_rt_string_result(status, encoded, "Int.toString");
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
  size_t haystack_capacity = 0;
  size_t needle_capacity = 0;
  uint16_t *haystack =
      tsp_str_to_utf16_units(object, &haystack_len, &haystack_capacity);
  uint16_t *needle =
      tsp_str_to_utf16_units(args[0], &needle_len, &needle_capacity);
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
  tsp_buf_free_atomic_accounted(
      haystack, tsp_size_mul(haystack_capacity, sizeof(uint16_t)));
  tsp_buf_free_atomic_accounted(
      needle, tsp_size_mul(needle_capacity, sizeof(uint16_t)));
  return tsp_int(result);
}

static TspValue tsp_std_string_starts_with(TspValue object, uint32_t argc,
                                           TspValue *args, bool ends) {
  size_t haystack_len = 0;
  size_t needle_len = 0;
  size_t haystack_capacity = 0;
  size_t needle_capacity = 0;
  uint16_t *haystack =
      tsp_str_to_utf16_units(object, &haystack_len, &haystack_capacity);
  uint16_t *needle =
      tsp_str_to_utf16_units(args[0], &needle_len, &needle_capacity);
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
  tsp_buf_free_atomic_accounted(
      haystack, tsp_size_mul(haystack_capacity, sizeof(uint16_t)));
  tsp_buf_free_atomic_accounted(
      needle, tsp_size_mul(needle_capacity, sizeof(uint16_t)));
  return tsp_bool(matches);
}

typedef TspRtStatus (*TspRtUnicodeOperation)(
    const uint8_t *bytes, size_t len, TspRtBytes *out);

static TspValue tsp_std_string_unicode(TspValue string_value,
                                       TspRtUnicodeOperation operation,
                                       const char *name) {
  TspString *string = (TspString *)string_value.as.obj;
  TspRtBytes output = {0};
  TspRtStatus status =
      operation((const uint8_t *)string->bytes, string->byte_len, &output);
  return tsp_rt_string_result(status, output, name);
}

static TspValue tsp_std_string_split(TspValue object, uint32_t argc,
                                     TspValue *args) {
  TspString *string = (TspString *)object.as.obj;
  bool has_separator = argc > 0 && args[0].tag == TSP_VAL_OBJ &&
                       args[0].as.obj != NULL &&
                       args[0].as.obj->kind == TSP_OBJ_STRING;
  const char *separator = "";
  size_t separator_len = 0;
  if (has_separator) {
    TspString *part = (TspString *)args[0].as.obj;
    separator = part->bytes;
    separator_len = part->byte_len;
  }
  int64_t limit = -1;
  if (argc > 1 && args[1].tag == TSP_VAL_INT) {
    limit = args[1].as.i;
  }
  TspRtBytes packed = {0};
  TspRtStatus status =
      tsp_rt_str_split((const uint8_t *)string->bytes, string->byte_len,
                       (const uint8_t *)separator, separator_len,
                       has_separator, limit, &packed);
  if (status != TSP_RT_OK) {
    tsp_rt_free_bytes(packed.data, packed.len);
    tsp_trap("String.split failed");
  }
  size_t count = 0;
  size_t offset = 0;
  while (offset + 4u <= packed.len) {
    uint32_t part_len = (uint32_t)packed.data[offset] |
                        ((uint32_t)packed.data[offset + 1u] << 8) |
                        ((uint32_t)packed.data[offset + 2u] << 16) |
                        ((uint32_t)packed.data[offset + 3u] << 24);
    offset += 4u;
    if (part_len > packed.len - offset) {
      tsp_rt_free_bytes(packed.data, packed.len);
      tsp_trap("corrupt String.split result");
    }
    count++;
    offset += part_len;
  }
  if (count > UINT32_MAX) {
    tsp_rt_free_bytes(packed.data, packed.len);
    tsp_trap("String.split result is too large");
  }
  TspValue roots[2] = {tsp_array_new(0u, NULL), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  offset = 0;
  for (uint32_t i = 0; i < (uint32_t)count; i++) {
    uint32_t part_len = (uint32_t)packed.data[offset] |
                        ((uint32_t)packed.data[offset + 1u] << 8) |
                        ((uint32_t)packed.data[offset + 2u] << 16) |
                        ((uint32_t)packed.data[offset + 3u] << 24);
    offset += 4u;
    roots[1] =
        tsp_str_from_literal((const char *)packed.data + offset, part_len);
    tsp_array_push(roots[0], roots[1]);
    offset += part_len;
  }
  TspValue result = roots[0];
  tsp_gc_pop_roots(&frame);
  tsp_rt_free_bytes(packed.data, packed.len);
  return result;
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
  if (strcmp(name, "compareTo") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    TspString *right = (TspString *)args[0].as.obj;
    int32_t order = tsp_rt_str_compare((const uint8_t *)string->bytes,
                                       string->byte_len,
                                       (const uint8_t *)right->bytes,
                                       right->byte_len);
    uint32_t tag = order < 0 ? 0u : order > 0 ? 2u : 1u;
    return tsp_enum_new(&tsp_std_ordering_meta, tag, 0u, NULL);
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
    if (index < 0 || (uint64_t)index >= string->length) {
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
    if (index < 0 || (uint64_t)index >= string->length) {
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
    return tsp_std_string_unicode(object, tsp_rt_unicode_to_upper,
                                  "String.toUpperCase");
  }
  if (strcmp(name, "toLowerCase") == 0) {
    return tsp_std_string_unicode(object, tsp_rt_unicode_to_lower,
                                  "String.toLowerCase");
  }
  if (strcmp(name, "trim") == 0) {
    return tsp_std_string_unicode(object, tsp_rt_unicode_trim,
                                  "String.trim");
  }
  if (strcmp(name, "trimStart") == 0) {
    return tsp_std_string_unicode(object, tsp_rt_unicode_trim_start,
                                  "String.trimStart");
  }
  if (strcmp(name, "trimEnd") == 0) {
    return tsp_std_string_unicode(object, tsp_rt_unicode_trim_end,
                                  "String.trimEnd");
  }
  if (strcmp(name, "toWellFormed") == 0) {
    return tsp_std_string_unicode(object, tsp_rt_unicode_to_well_formed,
                                  "String.toWellFormed");
  }
  if (strcmp(name, "includes") == 0 && argc > 0 &&
      tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
    size_t haystack_len = 0;
    size_t needle_len = 0;
    size_t haystack_capacity = 0;
    size_t needle_capacity = 0;
    uint16_t *haystack =
        tsp_str_to_utf16_units(object, &haystack_len, &haystack_capacity);
    uint16_t *needle =
        tsp_str_to_utf16_units(args[0], &needle_len, &needle_capacity);
    int64_t position = 0;
    if (argc > 1 && args[1].tag == TSP_VAL_INT) {
      position = tsp_std_clamp_unit_position(args[1].as.i, haystack_len);
    }
    size_t found = 0;
    bool present =
        tsp_std_units_find(haystack, haystack_len, needle, needle_len,
                           (size_t)position, &found);
    tsp_buf_free_atomic_accounted(
        haystack, tsp_size_mul(haystack_capacity, sizeof(uint16_t)));
    tsp_buf_free_atomic_accounted(
        needle, tsp_size_mul(needle_capacity, sizeof(uint16_t)));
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
  if (strcmp(name, "padStart") == 0 || strcmp(name, "padEnd") == 0) {
    TspString *string = (TspString *)object.as.obj;
    int64_t target = argc > 0 && args[0].tag == TSP_VAL_INT ? args[0].as.i : 0;
    TspString *fill = NULL;
    if (argc > 1 && tsp_is_obj_kind(args[1], TSP_OBJ_STRING)) {
      fill = (TspString *)args[1].as.obj;
    }
    static const char space[] = " ";
    TspRtBytes output = {0};
    TspRtStatus status = tsp_rt_str_pad(
        (const uint8_t *)string->bytes, string->byte_len,
        fill == NULL ? (const uint8_t *)space : (const uint8_t *)fill->bytes,
        fill == NULL ? 1u : fill->byte_len, target,
        strcmp(name, "padStart") == 0, &output);
    return tsp_rt_string_result(status, output, name);
  }
  if (strcmp(name, "split") == 0) {
    if (argc > 0 && tsp_is_obj_kind(args[0], TSP_OBJ_REGEXP)) {
      TspValue hook_args[2] = {object, argc > 1 ? args[1] : tsp_int(-1)};
      return tsp_call_primitive_method(args[0], "__tsp_split", 2u, hook_args);
    }
    return tsp_std_string_split(object, argc, args);
  }
  if ((strcmp(name, "replace") == 0 || strcmp(name, "replaceAll") == 0) &&
      argc >= 2 && tsp_is_obj_kind(args[0], TSP_OBJ_STRING) &&
      tsp_is_obj_kind(args[1], TSP_OBJ_STRING)) {
    TspString *string = (TspString *)object.as.obj;
    TspString *search = (TspString *)args[0].as.obj;
    TspString *replacement = (TspString *)args[1].as.obj;
    TspRtBytes output = {0};
    TspRtStatus status = tsp_rt_str_replace(
        (const uint8_t *)string->bytes, string->byte_len,
        (const uint8_t *)search->bytes, search->byte_len,
        (const uint8_t *)replacement->bytes, replacement->byte_len,
        strcmp(name, "replaceAll") == 0, &output);
    return tsp_rt_string_result(status, output, name);
  }
  if ((strcmp(name, "replace") == 0 || strcmp(name, "replaceAll") == 0) &&
      argc >= 2 && tsp_is_obj_kind(args[0], TSP_OBJ_STRING) &&
      tsp_std_string_callable(args[1])) {
    return tsp_std_string_replace_literal_callback(
        object, args[0], args[1], strcmp(name, "replaceAll") == 0);
  }
  if ((strcmp(name, "replace") == 0 || strcmp(name, "replaceAll") == 0) &&
      argc >= 2 && tsp_is_obj_kind(args[0], TSP_OBJ_REGEXP) &&
      (tsp_is_obj_kind(args[1], TSP_OBJ_STRING) || tsp_std_string_callable(args[1]))) {
    TspValue hook_args[3] = {object, args[1],
                             tsp_int(strcmp(name, "replaceAll") == 0 ? 1 : 0)};
    return tsp_call_primitive_method(args[0], "__tsp_replace", 3u,
                                     hook_args);
  }
  if (strcmp(name, "normalize") == 0) {
    TspString *string = (TspString *)object.as.obj;
    uint32_t form = 0;
    if (argc > 0 && tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      TspString *form_value = (TspString *)args[0].as.obj;
      if (form_value->byte_len == 3 && memcmp(form_value->bytes, "NFD", 3) == 0) form = 1;
      else if (form_value->byte_len == 4 && memcmp(form_value->bytes, "NFKC", 4) == 0) form = 2;
      else if (form_value->byte_len == 4 && memcmp(form_value->bytes, "NFKD", 4) == 0) form = 3;
      else if (form_value->byte_len != 3 || memcmp(form_value->bytes, "NFC", 3) != 0)
        tsp_trap("invalid normalization form");
    }
    TspRtBytes output = {0};
    TspRtStatus status = tsp_rt_str_normalize(
        (const uint8_t *)string->bytes, string->byte_len, form, &output);
    return tsp_rt_string_result(status, output, name);
  }
  if (strcmp(name, "repeat") == 0 && argc > 0 &&
      args[0].tag == TSP_VAL_INT) {
    TspString *string = (TspString *)object.as.obj;
    TspRtBytes output = {0};
    TspRtStatus status = tsp_rt_str_repeat(
        (const uint8_t *)string->bytes, string->byte_len, args[0].as.i,
        &output);
    return tsp_rt_string_result(status, output, name);
  }
  if (argc > 0 && tsp_is_obj_kind(args[0], TSP_OBJ_REGEXP)) {
    if (strcmp(name, "match") == 0) {
      return tsp_call_primitive_method(args[0], "__tsp_match", 1u, &object);
    }
    if (strcmp(name, "search") == 0) {
      return tsp_call_primitive_method(args[0], "__tsp_search", 1u, &object);
    }
    if (strcmp(name, "matchAll") == 0) {
      return tsp_call_primitive_method(args[0], "__tsp_match_all", 1u, &object);
    }
  }
  tsp_trapf("method not found: %s", name);
}
