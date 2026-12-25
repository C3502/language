/*
 * N1 standard library bridge: Console, basic Array/Tuple/Iterator support,
 * primitive Int/Float/String/Boolean/Error methods, and the explicit error
 * propagation slot used by try/catch/finally lowering.
 */

#include "tsp_runtime.h"

bool tsp_pending_error_flag = false;
TspValue tsp_pending_error_value;

void tsp_raise(TspValue error) {
  tsp_pending_error_flag = true;
  tsp_pending_error_value = error;
}

bool tsp_error_pending(void) {
  return tsp_pending_error_flag;
}

TspResult tsp_try_take(void) {
  TspResult result;
  if (tsp_pending_error_flag) {
    result.rejected = true;
    result.value = tsp_pending_error_value;
    tsp_pending_error_flag = false;
    tsp_pending_error_value = tsp_undefined();
  } else {
    result.rejected = false;
    result.value = tsp_undefined();
  }
  return result;
}

TspValue tsp_await(TspValue value) {
  if (!tsp_is_obj_kind(value, TSP_OBJ_PROMISE)) {
    return value;
  }
  TspPromise *promise = (TspPromise *)value.as.obj;
  if (!promise->settled) {
    tsp_trap("await on an unresolved Promise is not supported in N1");
  }
  if (promise->rejected) {
    tsp_raise(promise->value);
    return tsp_undefined();
  }
  return promise->value;
}

TspValue tsp_array_new(uint32_t count, TspValue *items) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = count;
  array->capacity = count;
  array->items = NULL;
  if (count > 0) {
    array->items = (TspValue *)malloc(sizeof(TspValue) * count);
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(array->items, items, sizeof(TspValue) * count);
  }
  return tsp_obj(&array->header);
}

TspValue tsp_tuple_new(uint32_t count, TspValue *items, bool is_readonly) {
  TspTuple *tuple = (TspTuple *)tsp_alloc(sizeof(TspTuple));
  tuple->header.kind = TSP_OBJ_TUPLE;
  tuple->header.type_id = 0;
  tuple->length = count;
  tuple->is_readonly = is_readonly;
  tuple->items = NULL;
  if (count > 0) {
    tuple->items = (TspValue *)malloc(sizeof(TspValue) * count);
    if (tuple->items == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(tuple->items, items, sizeof(TspValue) * count);
  }
  return tsp_obj(&tuple->header);
}

TspValue tsp_index_get(TspValue object, TspValue index) {
  if (tsp_is_obj_kind(object, TSP_OBJ_STRING)) {
    return tsp_str_index(object, index);
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= array->length) {
      tsp_trap("array index out of bounds");
    }
    return array->items[index.as.i];
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= tuple->length) {
      tsp_trap("tuple index out of bounds");
    }
    return tuple->items[index.as.i];
  }
  tsp_trap("value is not indexable");
}

void tsp_index_set(TspValue object, TspValue index, TspValue value) {
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= array->length) {
      tsp_trap("array index out of bounds");
    }
    array->items[index.as.i] = value;
    return;
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    TspTuple *tuple = (TspTuple *)object.as.obj;
    if (tuple->is_readonly) {
      tsp_trap("cannot assign to a readonly tuple");
    }
    if (index.tag != TSP_VAL_INT || index.as.i < 0 ||
        (uint64_t)index.as.i >= tuple->length) {
      tsp_trap("tuple index out of bounds");
    }
    tuple->items[index.as.i] = value;
    return;
  }
  tsp_trap("value is not index-writable");
}

static const char *const tsp_iterator_result_variants[] = {"Yield", "Done"};

const TspEnumMeta tsp_iterator_result_meta = {
    .name = "IteratorResult",
    .type_id = 0xFFFFFFF0u,
    .variant_names = tsp_iterator_result_variants,
    .variant_count = 2u,
};

static TspValue tsp_iterator_new(TspValue source) {
  TspIterator *iterator = (TspIterator *)tsp_alloc(sizeof(TspIterator));
  iterator->header.kind = TSP_OBJ_ITERATOR;
  iterator->header.type_id = 0;
  iterator->source = source;
  iterator->index = 0;
  return tsp_obj(&iterator->header);
}

TspValue tsp_iterator_next(TspValue iterator_value) {
  if (!tsp_is_obj_kind(iterator_value, TSP_OBJ_ITERATOR)) {
    tsp_trap("expected an iterator");
  }
  TspIterator *iterator = (TspIterator *)iterator_value.as.obj;
  TspValue payload[1];
  if (tsp_is_obj_kind(iterator->source, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)iterator->source.as.obj;
    if (iterator->index < array->length) {
      payload[0] = array->items[iterator->index];
      iterator->index++;
      return tsp_enum_new(&tsp_iterator_result_meta, 0, 1, payload);
    }
  }
  payload[0] = tsp_undefined();
  return tsp_enum_new(&tsp_iterator_result_meta, 1, 1, payload);
}

TspValue tsp_std_builtin(const char *module, const char *name) {
  TspBuiltin *builtin = (TspBuiltin *)tsp_alloc(sizeof(TspBuiltin));
  builtin->header.kind = TSP_OBJ_BUILTIN;
  builtin->header.type_id = 0;
  builtin->module = module;
  builtin->name = name;
  builtin->member = NULL;
  return tsp_obj(&builtin->header);
}

TspValue tsp_builtin_member(TspValue object, const char *name) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_BUILTIN)) {
    tsp_trap("expected a builtin namespace");
  }
  TspBuiltin *builtin = (TspBuiltin *)object.as.obj;
  if (builtin->member != NULL) {
    char message[256];
    snprintf(message, sizeof message, "nested builtin member not supported: %s",
             name);
    tsp_trap(message);
  }
  TspBuiltin *member = (TspBuiltin *)tsp_alloc(sizeof(TspBuiltin));
  member->header.kind = TSP_OBJ_BUILTIN;
  member->header.type_id = 0;
  member->module = builtin->module;
  member->name = builtin->name;
  member->member = name;
  return tsp_obj(&member->header);
}

TspValue tsp_call_builtin_method(TspValue object, const char *name,
                                 uint32_t argc, TspValue *args) {
  if (!tsp_is_obj_kind(object, TSP_OBJ_BUILTIN)) {
    tsp_trap("expected a builtin namespace");
  }
  TspBuiltin *builtin = (TspBuiltin *)object.as.obj;
  char full[256];
  if (builtin->member != NULL) {
    snprintf(full, sizeof full, "%s.%s.%s", builtin->name, builtin->member,
             name);
  } else {
    snprintf(full, sizeof full, "%s.%s", builtin->name, name);
  }
  return tsp_call_builtin_name(full, argc, args);
}

static TspValue tsp_console_write(FILE *stream, uint32_t argc, TspValue *args) {
  TspValue argument = argc > 0 ? args[0] : tsp_undefined();
  TspValue text = tsp_to_string(argument);
  TspString *string = (TspString *)text.as.obj;
  if (string->byte_len > 0) {
    fwrite(string->bytes, 1, string->byte_len, stream);
  }
  fputc('\n', stream);
  fflush(stream);
  return tsp_undefined();
}

static TspValue tsp_error_create(uint32_t argc, TspValue *args) {
  TspError *error = (TspError *)tsp_alloc(sizeof(TspError));
  error->header.kind = TSP_OBJ_ERROR;
  error->header.type_id = 0;
  error->name = tsp_undefined();
  error->message = tsp_undefined();
  error->cause = tsp_undefined();
  error->stack = tsp_undefined();
  TspValue error_value = tsp_obj(&error->header);
  TspValue roots[1] = {error_value};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 1);
  error->name = tsp_str_from_cstr("Error");
  error->message = argc > 0 ? args[0] : tsp_str_from_cstr("");
  error->cause = argc > 1 ? args[1] : tsp_undefined();
  tsp_gc_pop_roots(&frame);
  return error_value;
}

static size_t tsp_encode_utf8(uint32_t codepoint, char out[4]) {
  if (codepoint < 0x80) {
    out[0] = (char)codepoint;
    return 1;
  }
  if (codepoint < 0x800) {
    out[0] = (char)(0xC0 | (codepoint >> 6));
    out[1] = (char)(0x80 | (codepoint & 0x3F));
    return 2;
  }
  if (codepoint < 0x10000) {
    out[0] = (char)(0xE0 | (codepoint >> 12));
    out[1] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
    out[2] = (char)(0x80 | (codepoint & 0x3F));
    return 3;
  }
  out[0] = (char)(0xF0 | (codepoint >> 18));
  out[1] = (char)(0x80 | ((codepoint >> 12) & 0x3F));
  out[2] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
  out[3] = (char)(0x80 | (codepoint & 0x3F));
  return 4;
}

TspValue tsp_call_builtin_name(const char *name, uint32_t argc, TspValue *args) {
  if (strcmp(name, "Console.info") == 0) {
    return tsp_console_write(stdout, argc, args);
  }
  if (strcmp(name, "Console.warn") == 0 || strcmp(name, "Console.error") == 0) {
    return tsp_console_write(stderr, argc, args);
  }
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
    return tsp_float(DBL_MIN);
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
  if (strcmp(name, "Error") == 0 || strcmp(name, "Error.constructor") == 0) {
    return tsp_error_create(argc, args);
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
  if (strcmp(name, "String.fromCharCode") == 0) {
    char buffer[512];
    size_t used = 0;
    for (uint32_t i = 0; i < argc; i++) {
      if (args[i].tag != TSP_VAL_INT) {
        tsp_trap("String.fromCharCode expects Int arguments");
      }
      uint32_t code = (uint32_t)(args[i].as.i & 0xFFFF);
      char encoded[4];
      size_t length = tsp_encode_utf8(code, encoded);
      if (used + length >= sizeof buffer) {
        break;
      }
      memcpy(buffer + used, encoded, length);
      used += length;
    }
    return tsp_str_from_literal(buffer, used);
  }
  if (strcmp(name, "String.fromCodePoint") == 0) {
    char buffer[512];
    size_t used = 0;
    for (uint32_t i = 0; i < argc; i++) {
      if (args[i].tag != TSP_VAL_INT) {
        tsp_trap("String.fromCodePoint expects Int arguments");
      }
      int64_t code = args[i].as.i;
      if (code < 0 || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) {
        tsp_trap("invalid code point");
      }
      char encoded[4];
      size_t length = tsp_encode_utf8((uint32_t)code, encoded);
      if (used + length >= sizeof buffer) {
        break;
      }
      memcpy(buffer + used, encoded, length);
      used += length;
    }
    return tsp_str_from_literal(buffer, used);
  }
  char message[256];
  snprintf(message, sizeof message, "unknown standard library builtin: %s", name);
  tsp_trap(message);
}

static TspValue tsp_int_to_string_radix(int64_t value, int radix) {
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

static TspValue tsp_string_slice(TspValue string_value, uint32_t argc,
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
    start = length + start;
  }
  if (end < 0) {
    end = length + end;
  }
  if (start < 0) {
    start = 0;
  }
  if (end > length) {
    end = length;
  }
  if (end < start) {
    end = start;
  }
  size_t byte_start = (size_t)start;
  size_t byte_end = (size_t)end;
  if (byte_end > string->byte_len) {
    byte_end = string->byte_len;
  }
  if (byte_start > string->byte_len) {
    byte_start = string->byte_len;
  }
  if (byte_end < byte_start) {
    byte_end = byte_start;
  }
  return tsp_str_from_literal(string->bytes + byte_start, byte_end - byte_start);
}

static TspValue tsp_string_case(TspValue string_value, bool upper) {
  TspString *string = (TspString *)string_value.as.obj;
  TspString *result =
      (TspString *)tsp_alloc(sizeof(TspString) + string->byte_len + 1);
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

TspValue tsp_call_primitive_method(TspValue object, const char *name,
                                   uint32_t argc, TspValue *args) {
  if (object.tag == TSP_VAL_INT) {
    if (strcmp(name, "toString") == 0) {
      if (argc > 0 && args[0].tag == TSP_VAL_INT && args[0].as.i != 10) {
        return tsp_int_to_string_radix(object.as.i, (int)args[0].as.i);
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
  }
  if (object.tag == TSP_VAL_FLOAT) {
    double value = object.as.f;
    if (strcmp(name, "toString") == 0) {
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
      char buffer[512];
      snprintf(buffer, sizeof buffer, "%.*f", (int)digits, value);
      return tsp_str_from_cstr(buffer);
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
    }
  }
  if (object.tag == TSP_VAL_BOOL) {
    if (strcmp(name, "toString") == 0) {
      return tsp_str_from_cstr(object.as.b ? "true" : "false");
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_STRING)) {
    TspString *string = (TspString *)object.as.obj;
    if (strcmp(name, "toString") == 0) {
      return object;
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
        TspValue part = tsp_to_string(args[i]);
        roots[1] = part;
        result = tsp_str_concat(roots[0], roots[1]);
        roots[0] = result;
      }
      tsp_gc_pop_roots(&frame);
      return result;
    }
    if (strcmp(name, "slice") == 0) {
      return tsp_string_slice(object, argc, args);
    }
    if (strcmp(name, "toUpperCase") == 0) {
      return tsp_string_case(object, true);
    }
    if (strcmp(name, "toLowerCase") == 0) {
      return tsp_string_case(object, false);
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
      TspString *needle = (TspString *)args[0].as.obj;
      if (needle->byte_len == 0) {
        return tsp_bool(true);
      }
      if (needle->byte_len > string->byte_len) {
        return tsp_bool(false);
      }
      for (size_t i = 0; i + needle->byte_len <= string->byte_len; i++) {
        if (memcmp(string->bytes + i, needle->bytes, needle->byte_len) == 0) {
          return tsp_bool(true);
        }
      }
      return tsp_bool(false);
    }
    if (strcmp(name, "startsWith") == 0 && argc > 0 &&
        tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      TspString *prefix = (TspString *)args[0].as.obj;
      return tsp_bool(prefix->byte_len <= string->byte_len &&
                      memcmp(string->bytes, prefix->bytes, prefix->byte_len) ==
                          0);
    }
    if (strcmp(name, "endsWith") == 0 && argc > 0 &&
        tsp_is_obj_kind(args[0], TSP_OBJ_STRING)) {
      TspString *suffix = (TspString *)args[0].as.obj;
      return tsp_bool(suffix->byte_len <= string->byte_len &&
                      memcmp(string->bytes + string->byte_len -
                                 suffix->byte_len,
                             suffix->bytes, suffix->byte_len) == 0);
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
        memcpy(buffer + i * string->byte_len, string->bytes,
               string->byte_len);
      }
      buffer[total] = '\0';
      TspValue result = tsp_str_from_literal(buffer, total);
      free(buffer);
      return result;
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ARRAY)) {
    TspArray *array = (TspArray *)object.as.obj;
    if (strcmp(name, "push") == 0) {
      uint32_t needed = array->length + argc;
      if (needed > array->capacity) {
        uint32_t next_capacity = array->capacity == 0 ? 4 : array->capacity;
        while (next_capacity < needed) {
          next_capacity *= 2;
        }
        TspValue *next = (TspValue *)realloc(
            array->items, sizeof(TspValue) * next_capacity);
        if (next == NULL) {
          tsp_trap("out of memory");
        }
        array->items = next;
        array->capacity = next_capacity;
      }
      for (uint32_t i = 0; i < argc; i++) {
        array->items[array->length + i] = args[i];
      }
      array->length = needed;
      return tsp_int((int64_t)array->length);
    }
    if (strcmp(name, "iterator") == 0) {
      return tsp_iterator_new(object);
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ITERATOR)) {
    if (strcmp(name, "next") == 0) {
      return tsp_iterator_next(object);
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ERROR)) {
    if (strcmp(name, "toString") == 0) {
      TspError *error = (TspError *)object.as.obj;
      TspValue roots[3] = {error->name, error->message, tsp_undefined()};
      TspRootFrame frame;
      tsp_gc_push_roots(&frame, roots, 3);
      roots[2] = tsp_str_concat(roots[0], tsp_str_from_cstr(": "));
      TspValue result = tsp_str_concat(roots[2], tsp_to_string(roots[1]));
      tsp_gc_pop_roots(&frame);
      return result;
    }
  }
  if (tsp_is_obj_kind(object, TSP_OBJ_ENUM) ||
      tsp_is_obj_kind(object, TSP_OBJ_TUPLE)) {
    if (strcmp(name, "toString") == 0) {
      return tsp_to_string(object);
    }
  }
  char message[256];
  snprintf(message, sizeof message, "method not found: %s", name);
  tsp_trap(message);
}
