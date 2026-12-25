/*
 * Standard library bridge: Console, Error, Math, Json, Int/Float parsing,
 * Process, primitive methods, and explicit error propagation slots.
 */

#include "tsp_runtime.h"
#include <errno.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

bool tsp_pending_error_flag = false;
TspValue tsp_pending_error_value;

static int tsp_std_process_argc = 0;
static char **tsp_std_process_argv = NULL;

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

void tsp_process_set_arguments(int argc, char **argv) {
  tsp_std_process_argc = argc;
  tsp_std_process_argv = argv;
#ifdef _WIN32
  (void)_setmode(_fileno(stdout), _O_BINARY);
  (void)_setmode(_fileno(stderr), _O_BINARY);
#endif
}

static TspValue tsp_std_error_new(const char *name, const char *message) {
  TspError *error = (TspError *)tsp_alloc(sizeof(TspError));
  error->header.kind = TSP_OBJ_ERROR;
  error->header.type_id = 0;
  error->name = tsp_undefined();
  error->message = tsp_undefined();
  error->cause = tsp_undefined();
  error->stack = tsp_undefined();
  TspValue error_value = tsp_obj(&error->header);
  TspValue roots[3] = {error_value, tsp_undefined(), tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 3);
  roots[1] = tsp_str_from_cstr(name);
  roots[2] = tsp_str_from_cstr(message);
  error->name = roots[1];
  error->message = roots[2];
  error->cause = tsp_undefined();
  error->stack = tsp_undefined();
  tsp_gc_pop_roots(&frame);
  return error_value;
}

static TspValue tsp_std_error_create(uint32_t argc, TspValue *args) {
  TspValue message = argc > 0 ? tsp_to_string(args[0])
                              : tsp_str_from_cstr("");
  TspValue roots[2] = {message, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  TspString *text = (TspString *)roots[0].as.obj;
  char *copy = (char *)malloc(text->byte_len + 1u);
  if (copy == NULL) {
    tsp_trap("out of memory");
  }
  memcpy(copy, text->bytes, text->byte_len);
  copy[text->byte_len] = '\0';
  roots[1] = tsp_std_error_new("Error", copy);
  free(copy);
  TspError *error = (TspError *)roots[1].as.obj;
  error->cause = argc > 1 ? args[1] : tsp_undefined();
  tsp_gc_pop_roots(&frame);
  return roots[1];
}

static TspValue tsp_std_console_write(FILE *stream, uint32_t argc,
                                      TspValue *args) {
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

static size_t tsp_std_encode_utf8(uint32_t codepoint, char out[4]) {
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

static bool tsp_std_number(TspValue value, double *out) {
  if (value.tag == TSP_VAL_INT) {
    *out = (double)value.as.i;
    return true;
  }
  if (value.tag == TSP_VAL_FLOAT) {
    *out = value.as.f;
    return true;
  }
  return false;
}

static bool tsp_std_all_int(uint32_t argc, TspValue *args) {
  for (uint32_t i = 0; i < argc; i++) {
    if (args[i].tag != TSP_VAL_INT) {
      return false;
    }
  }
  return true;
}

static TspValue tsp_std_math_absolute(TspValue value) {
  if (value.tag == TSP_VAL_INT) {
    if (value.as.i == INT64_MIN) {
      tsp_trap("Int absolute value overflow");
    }
    return tsp_int(value.as.i < 0 ? -value.as.i : value.as.i);
  }
  double number = 0.0;
  if (!tsp_std_number(value, &number)) {
    tsp_trap("absolute expects a number");
  }
  return tsp_float(fabs(number));
}

static TspValue tsp_std_math_minimum(uint32_t argc, TspValue *args) {
  if (tsp_std_all_int(argc, args)) {
    if (argc == 0) {
      tsp_trap("Int minimum expects at least one argument");
    }
    int64_t result = args[0].as.i;
    for (uint32_t i = 1; i < argc; i++) {
      if (args[i].as.i < result) {
        result = args[i].as.i;
      }
    }
    return tsp_int(result);
  }
  double result = INFINITY;
  for (uint32_t i = 0; i < argc; i++) {
    double number = 0.0;
    if (!tsp_std_number(args[i], &number)) {
      tsp_trap("minimum expects numbers");
    }
    if (isnan(number)) {
      return tsp_float(NAN);
    }
    if (number < result || (number == 0.0 && result == 0.0 &&
                            signbit(number))) {
      result = number;
    }
  }
  return tsp_float(result);
}

static TspValue tsp_std_math_maximum(uint32_t argc, TspValue *args) {
  if (tsp_std_all_int(argc, args)) {
    if (argc == 0) {
      tsp_trap("Int maximum expects at least one argument");
    }
    int64_t result = args[0].as.i;
    for (uint32_t i = 1; i < argc; i++) {
      if (args[i].as.i > result) {
        result = args[i].as.i;
      }
    }
    return tsp_int(result);
  }
  double result = -INFINITY;
  for (uint32_t i = 0; i < argc; i++) {
    double number = 0.0;
    if (!tsp_std_number(args[i], &number)) {
      tsp_trap("maximum expects numbers");
    }
    if (isnan(number)) {
      return tsp_float(NAN);
    }
    if (number > result || (number == 0.0 && result == 0.0 &&
                            !signbit(number))) {
      result = number;
    }
  }
  return tsp_float(result);
}

static TspValue tsp_std_math_clamp(uint32_t argc, TspValue *args) {
  if (argc < 3) {
    tsp_trap("clamp expects value, minimum, and maximum");
  }
  if (args[0].tag == TSP_VAL_INT && args[1].tag == TSP_VAL_INT &&
      args[2].tag == TSP_VAL_INT) {
    if (args[1].as.i > args[2].as.i) {
      tsp_trap("clamp minimum is greater than maximum");
    }
    if (args[0].as.i < args[1].as.i) {
      return args[1];
    }
    if (args[0].as.i > args[2].as.i) {
      return args[2];
    }
    return args[0];
  }
  double value = 0.0;
  double minimum = 0.0;
  double maximum = 0.0;
  if (!tsp_std_number(args[0], &value) ||
      !tsp_std_number(args[1], &minimum) ||
      !tsp_std_number(args[2], &maximum)) {
    tsp_trap("clamp expects numbers");
  }
  if (minimum > maximum) {
    tsp_trap("clamp minimum is greater than maximum");
  }
  if (isnan(value) || isnan(minimum) || isnan(maximum)) {
    return tsp_float(NAN);
  }
  if (value < minimum) {
    return tsp_float(minimum);
  }
  if (value > maximum) {
    return tsp_float(maximum);
  }
  return tsp_float(value);
}

static TspValue tsp_std_math_unary(const char *name, uint32_t argc,
                                   TspValue *args) {
  double value = 0.0;
  if (argc == 0 || !tsp_std_number(args[0], &value)) {
    tsp_trap("math function expects a number");
  }
  if (strcmp(name, "floor") == 0) {
    return tsp_float(floor(value));
  }
  if (strcmp(name, "ceiling") == 0) {
    return tsp_float(ceil(value));
  }
  if (strcmp(name, "round") == 0) {
    if (!isfinite(value)) {
      return tsp_float(value);
    }
    if (value >= -0.5 && value < 0.0) {
      return tsp_float(-0.0);
    }
    return tsp_float(floor(value + 0.5));
  }
  if (strcmp(name, "truncate") == 0) {
    return tsp_float(trunc(value));
  }
  if (strcmp(name, "squareRoot") == 0) {
    return tsp_float(sqrt(value));
  }
  if (strcmp(name, "cubeRoot") == 0) {
    return tsp_float(cbrt(value));
  }
  if (strcmp(name, "sign") == 0) {
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      return tsp_int(args[0].as.i < 0 ? -1 : (args[0].as.i > 0 ? 1 : 0));
    }
    if (isnan(value) || value == 0.0) {
      return tsp_float(value);
    }
    return tsp_float(value < 0.0 ? -1.0 : 1.0);
  }
  tsp_trap("unknown math function");
}

static TspValue tsp_std_math_builtin(const char *name, uint32_t argc,
                                     TspValue *args) {
  if (strcmp(name, "getPi") == 0) {
    return tsp_float(3.14159265358979323846);
  }
  if (strcmp(name, "getEulerNumber") == 0) {
    return tsp_float(2.71828182845904523536);
  }
  if (strcmp(name, "getNaturalLogarithmOf2") == 0) {
    return tsp_float(0.69314718055994530942);
  }
  if (strcmp(name, "getNaturalLogarithmOf10") == 0) {
    return tsp_float(2.30258509299404568402);
  }
  if (strcmp(name, "getLogarithm2OfE") == 0) {
    return tsp_float(1.44269504088896340736);
  }
  if (strcmp(name, "getLogarithm10OfE") == 0) {
    return tsp_float(0.43429448190325182765);
  }
  if (strcmp(name, "getSquareRootOf2") == 0) {
    return tsp_float(1.41421356237309504880);
  }
  if (strcmp(name, "getSquareRootOfHalf") == 0) {
    return tsp_float(0.70710678118654752440);
  }
  if (strcmp(name, "absolute") == 0) {
    if (argc == 0) {
      tsp_trap("absolute expects a value");
    }
    return tsp_std_math_absolute(args[0]);
  }
  if (strcmp(name, "minimum") == 0) {
    return tsp_std_math_minimum(argc, args);
  }
  if (strcmp(name, "maximum") == 0) {
    return tsp_std_math_maximum(argc, args);
  }
  if (strcmp(name, "clamp") == 0) {
    return tsp_std_math_clamp(argc, args);
  }
  if (strcmp(name, "power") == 0) {
    double base = 0.0;
    double exponent = 0.0;
    if (argc < 2 || !tsp_std_number(args[0], &base) ||
        !tsp_std_number(args[1], &exponent)) {
      tsp_trap("power expects two numbers");
    }
    return tsp_float(pow(base, exponent));
  }
  if (strcmp(name, "hypotenuse") == 0) {
    double sum = 0.0;
    bool has_infinity = false;
    bool has_nan = false;
    for (uint32_t i = 0; i < argc; i++) {
      double number = 0.0;
      if (!tsp_std_number(args[i], &number)) {
        tsp_trap("hypotenuse expects numbers");
      }
      if (isinf(number)) {
        has_infinity = true;
      } else if (isnan(number)) {
        has_nan = true;
      } else {
        sum += number * number;
      }
    }
    if (has_infinity) {
      return tsp_float(INFINITY);
    }
    if (has_nan) {
      return tsp_float(NAN);
    }
    return tsp_float(sqrt(sum));
  }
  return tsp_std_math_unary(name, argc, args);
}

static void tsp_std_buf_append(char **buffer, size_t *used, size_t *capacity,
                               const char *bytes, size_t byte_len) {
  if (*used + byte_len + 1u > *capacity) {
    size_t next = *capacity == 0 ? 64u : *capacity;
    while (next < *used + byte_len + 1u) {
      next *= 2u;
    }
    char *grown = (char *)realloc(*buffer, next);
    if (grown == NULL) {
      tsp_trap("out of memory");
    }
    *buffer = grown;
    *capacity = next;
  }
  memcpy(*buffer + *used, bytes, byte_len);
  *used += byte_len;
}

static const char *const tsp_std_json_value_variants[] = {
    "Null", "Boolean", "Number", "String", "Array", "Object"};

static const TspEnumMeta tsp_std_json_value_meta = {
    .name = "JsonValue",
    .type_id = 0xFFFFFFE0u,
    .variant_names = tsp_std_json_value_variants,
    .variant_count = 6u,
};

static TspValue tsp_std_json_value_construct(const char *name, uint32_t argc,
                                             TspValue *args) {
  uint32_t variant = 0;
  if (strcmp(name, "JsonValue.Null") == 0) {
    variant = 0;
  } else if (strcmp(name, "JsonValue.Boolean") == 0) {
    variant = 1;
  } else if (strcmp(name, "JsonValue.Number") == 0) {
    variant = 2;
  } else if (strcmp(name, "JsonValue.String") == 0) {
    variant = 3;
  } else if (strcmp(name, "JsonValue.Array") == 0) {
    variant = 4;
  } else {
    variant = 5;
  }
  uint32_t count = variant == 0 ? 0u : 1u;
  TspValue payload[1] = {argc > 0 ? args[0] : tsp_undefined()};
  return tsp_enum_new(&tsp_std_json_value_meta, variant, count, payload);
}

static bool tsp_std_json_string(char **buffer, size_t *used, size_t *capacity,
                                TspString *string) {
  tsp_std_buf_append(buffer, used, capacity, "\"", 1u);
  for (size_t i = 0; i < string->byte_len; i++) {
    unsigned char ch = (unsigned char)string->bytes[i];
    if (ch == '"') {
      tsp_std_buf_append(buffer, used, capacity, "\\\"", 2u);
    } else if (ch == '\\') {
      tsp_std_buf_append(buffer, used, capacity, "\\\\", 2u);
    } else if (ch == '\n') {
      tsp_std_buf_append(buffer, used, capacity, "\\n", 2u);
    } else if (ch == '\r') {
      tsp_std_buf_append(buffer, used, capacity, "\\r", 2u);
    } else if (ch == '\t') {
      tsp_std_buf_append(buffer, used, capacity, "\\t", 2u);
    } else if (ch < 0x20u) {
      char escaped[7];
      snprintf(escaped, sizeof escaped, "\\u%04x", ch);
      tsp_std_buf_append(buffer, used, capacity, escaped, 6u);
    } else {
      char byte = (char)ch;
      tsp_std_buf_append(buffer, used, capacity, &byte, 1u);
    }
  }
  tsp_std_buf_append(buffer, used, capacity, "\"", 1u);
  return true;
}

static bool tsp_std_json_encode(char **buffer, size_t *used, size_t *capacity,
                                TspValue value, TspHeader **stack,
                                size_t depth, size_t limit) {
  if (value.tag == TSP_VAL_UNDEFINED) {
    return false;
  }
  if (value.tag == TSP_VAL_NULL) {
    tsp_std_buf_append(buffer, used, capacity, "null", 4u);
    return true;
  }
  if (value.tag == TSP_VAL_BOOL) {
    const char *text = value.as.b ? "true" : "false";
    tsp_std_buf_append(buffer, used, capacity, text, strlen(text));
    return true;
  }
  if (value.tag == TSP_VAL_INT) {
    char number[64];
    int length = snprintf(number, sizeof number, "%" PRId64, value.as.i);
    tsp_std_buf_append(buffer, used, capacity, number, (size_t)length);
    return true;
  }
  if (value.tag == TSP_VAL_FLOAT) {
    if (!isfinite(value.as.f)) {
      return false;
    }
    char number[64];
    int length = snprintf(number, sizeof number, "%.17g", value.as.f);
    tsp_std_buf_append(buffer, used, capacity, number, (size_t)length);
    return true;
  }
  if (value.tag != TSP_VAL_OBJ || value.as.obj == NULL) {
    return false;
  }
  TspHeader *header = value.as.obj;
  if (header->kind == TSP_OBJ_STRING) {
    return tsp_std_json_string(buffer, used, capacity, (TspString *)header);
  }
  for (size_t i = 0; i < depth; i++) {
    if (stack[i] == header) {
      return false;
    }
  }
  if (depth >= limit) {
    return false;
  }
  stack[depth] = header;
  if (header->kind == TSP_OBJ_ENUM) {
    TspEnum *enumeration = (TspEnum *)header;
    if (enumeration->meta == &tsp_std_json_value_meta) {
      if (enumeration->variant == 0u) {
        tsp_std_buf_append(buffer, used, capacity, "null", 4u);
        return true;
      }
      if (enumeration->variant == 1u && enumeration->payload_count > 0u &&
          enumeration->payload[0].tag == TSP_VAL_BOOL) {
        const char *text = enumeration->payload[0].as.b ? "true" : "false";
        tsp_std_buf_append(buffer, used, capacity, text, strlen(text));
        return true;
      }
      if (enumeration->variant == 2u && enumeration->payload_count > 0u &&
          enumeration->payload[0].tag == TSP_VAL_FLOAT) {
        double number = enumeration->payload[0].as.f;
        if (!isfinite(number)) {
          return false;
        }
        char rendered[64];
        int length = snprintf(rendered, sizeof rendered, "%.17g", number);
        tsp_std_buf_append(buffer, used, capacity, rendered, (size_t)length);
        return true;
      }
      if (enumeration->variant == 3u && enumeration->payload_count > 0u &&
          tsp_is_obj_kind(enumeration->payload[0], TSP_OBJ_STRING)) {
        return tsp_std_json_string(buffer, used, capacity,
                                   (TspString *)enumeration->payload[0].as.obj);
      }
      if (enumeration->variant == 4u && enumeration->payload_count > 0u) {
        TspValue items_value = enumeration->payload[0];
        if (!tsp_is_obj_kind(items_value, TSP_OBJ_ARRAY)) {
          return false;
        }
        TspArray *array = (TspArray *)items_value.as.obj;
        tsp_std_buf_append(buffer, used, capacity, "[", 1u);
        for (uint32_t i = 0; i < array->length; i++) {
          if (i > 0) {
            tsp_std_buf_append(buffer, used, capacity, ",", 1u);
          }
          if (!tsp_std_json_encode(buffer, used, capacity, array->items[i],
                                   stack, depth + 1u, limit)) {
            return false;
          }
        }
        tsp_std_buf_append(buffer, used, capacity, "]", 1u);
        return true;
      }
      if (enumeration->variant == 5u && enumeration->payload_count > 0u &&
          tsp_is_obj_kind(enumeration->payload[0], TSP_OBJ_MAP)) {
        TspMap *map = (TspMap *)enumeration->payload[0].as.obj;
        tsp_std_buf_append(buffer, used, capacity, "{", 1u);
        for (uint32_t i = 0; i < map->size; i++) {
          if (!tsp_is_obj_kind(map->entries[i].key, TSP_OBJ_STRING)) {
            return false;
          }
          if (i > 0) {
            tsp_std_buf_append(buffer, used, capacity, ",", 1u);
          }
          if (!tsp_std_json_string(
                  buffer, used, capacity,
                  (TspString *)map->entries[i].key.as.obj)) {
            return false;
          }
          tsp_std_buf_append(buffer, used, capacity, ":", 1u);
          if (!tsp_std_json_encode(buffer, used, capacity,
                                   map->entries[i].value, stack, depth + 1u,
                                   limit)) {
            return false;
          }
        }
        tsp_std_buf_append(buffer, used, capacity, "}", 1u);
        return true;
      }
    }
    return false;
  }
  if (header->kind == TSP_OBJ_ARRAY || header->kind == TSP_OBJ_TUPLE) {
    uint32_t count = 0;
    TspValue *items = NULL;
    if (header->kind == TSP_OBJ_ARRAY) {
      TspArray *array = (TspArray *)header;
      count = array->length;
      items = array->items;
    } else {
      TspTuple *tuple = (TspTuple *)header;
      count = tuple->length;
      items = tuple->items;
    }
    tsp_std_buf_append(buffer, used, capacity, "[", 1u);
    for (uint32_t i = 0; i < count; i++) {
      if (i > 0) {
        tsp_std_buf_append(buffer, used, capacity, ",", 1u);
      }
      if (items[i].tag == TSP_VAL_UNDEFINED) {
        tsp_std_buf_append(buffer, used, capacity, "null", 4u);
      } else if (!tsp_std_json_encode(buffer, used, capacity, items[i], stack,
                                      depth + 1u, limit)) {
        return false;
      }
    }
    tsp_std_buf_append(buffer, used, capacity, "]", 1u);
    return true;
  }
  return false;
}

static TspValue tsp_std_json_stringify(uint32_t argc, TspValue *args) {
  TspValue value = argc > 0 ? args[0] : tsp_undefined();
  char *buffer = NULL;
  size_t used = 0;
  size_t capacity = 0;
  TspHeader *stack[64];
  bool success = tsp_std_json_encode(&buffer, &used, &capacity, value, stack,
                                     0u, 64u);
  if (!success) {
    free(buffer);
    return tsp_promise_rejected(
        tsp_std_error_new("Error", "value is not JSON serializable"));
  }
  TspValue text = tsp_str_from_literal(buffer == NULL ? "" : buffer, used);
  free(buffer);
  return tsp_promise_resolved(text);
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

static TspValue tsp_std_int_parse(uint32_t argc, TspValue *args) {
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

static TspValue tsp_std_float_parse(uint32_t argc, TspValue *args) {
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

static TspValue tsp_std_process_arguments(void) {
  TspArray *array = (TspArray *)tsp_alloc(sizeof(TspArray));
  array->header.kind = TSP_OBJ_ARRAY;
  array->header.type_id = 0;
  array->length = (uint32_t)tsp_std_process_argc;
  array->capacity = array->length;
  array->items = NULL;
  TspValue array_value = tsp_obj(&array->header);
  TspValue roots[2] = {array_value, tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 2);
  if (array->length > 0) {
    array->items = (TspValue *)malloc(sizeof(TspValue) * array->length);
    if (array->items == NULL) {
      tsp_trap("out of memory");
    }
    for (uint32_t i = 0; i < array->length; i++) {
      roots[1] = tsp_str_from_cstr(tsp_std_process_argv[i]);
      array->items[i] = roots[1];
    }
  }
  tsp_gc_pop_roots(&frame);
  return array_value;
}

TspValue tsp_std_builtin(const char *module, const char *name) {
  (void)module;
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

static bool tsp_std_math_name(const char *name, const char **out) {
  if (strncmp(name, "Math.", 5u) == 0) {
    *out = name + 5;
    return true;
  }
  static const char *const names[] = {
      "getPi", "getEulerNumber", "getNaturalLogarithmOf2",
      "getNaturalLogarithmOf10", "getLogarithm2OfE", "getLogarithm10OfE",
      "getSquareRootOf2", "getSquareRootOfHalf", "absolute", "minimum",
      "maximum", "clamp", "floor", "ceiling", "round", "truncate",
      "squareRoot", "cubeRoot", "sign", "power", "hypotenuse"};
  for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
    if (strcmp(name, names[i]) == 0) {
      *out = name;
      return true;
    }
  }
  return false;
}

TspValue tsp_call_builtin_name(const char *name, uint32_t argc,
                               TspValue *args) {
  if (strcmp(name, "Console.info") == 0 ||
      strcmp(name, "Console.log") == 0) {
    return tsp_std_console_write(stdout, argc, args);
  }
  if (strcmp(name, "Console.warn") == 0 ||
      strcmp(name, "Console.error") == 0) {
    return tsp_std_console_write(stderr, argc, args);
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
  if (strncmp(name, "JsonValue.", 10u) == 0) {
    return tsp_std_json_value_construct(name, argc, args);
  }
  if (strcmp(name, "Json.stringify") == 0) {
    return tsp_std_json_stringify(argc, args);
  }
  if (strcmp(name, "Process.getCurrentProcess") == 0) {
    return tsp_std_builtin("process", "Process");
  }
  if (strcmp(name, "Process.getArguments") == 0) {
    return tsp_std_process_arguments();
  }
  if (strcmp(name, "Process.exit") == 0) {
    int code = 0;
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      code = (int)args[0].as.i;
    }
    fflush(NULL);
    exit(code);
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
      size_t length = tsp_std_encode_utf8(code, encoded);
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
      size_t length = tsp_std_encode_utf8((uint32_t)code, encoded);
      if (used + length >= sizeof buffer) {
        break;
      }
      memcpy(buffer + used, encoded, length);
      used += length;
    }
    return tsp_str_from_literal(buffer, used);
  }
  if (strcmp(name, "Map") == 0 || strcmp(name, "Map.constructor") == 0 ||
      strcmp(name, "Set") == 0 || strcmp(name, "Set.constructor") == 0) {
    return tsp_collections_builtin(name, argc, args);
  }
  if (strncmp(name, "Promise", 7u) == 0) {
    return tsp_promise_builtin(name, argc, args);
  }
  const char *math_name = NULL;
  if (tsp_std_math_name(name, &math_name)) {
    return tsp_std_math_builtin(math_name, argc, args);
  }
  char message[256];
  snprintf(message, sizeof message, "unknown standard library builtin: %s",
           name);
  tsp_trap(message);
}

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

static TspValue tsp_std_string_case(TspValue string_value, bool upper) {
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

static TspValue tsp_std_string_method(TspValue object, const char *name,
                                      uint32_t argc, TspValue *args) {
  TspString *string = (TspString *)object.as.obj;
  if (strcmp(name, "toString") == 0) {
    return object;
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
                    memcmp(string->bytes + string->byte_len - suffix->byte_len,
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
      memcpy(buffer + i * string->byte_len, string->bytes, string->byte_len);
    }
    buffer[total] = '\0';
    TspValue result = tsp_str_from_literal(buffer, total);
    free(buffer);
    return result;
  }
  char message[256];
  snprintf(message, sizeof message, "method not found: %s", name);
  tsp_trap(message);
}

TspValue tsp_call_primitive_method(TspValue object, const char *name,
                                   uint32_t argc, TspValue *args) {
  if (object.tag == TSP_VAL_INT) {
    if (strcmp(name, "toString") == 0) {
      if (argc > 0 && args[0].tag == TSP_VAL_INT && args[0].as.i != 10) {
        return tsp_std_int_to_string_radix(object.as.i, (int)args[0].as.i);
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
    return tsp_call_promise_method(object, name, argc, args);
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
  char message[256];
  snprintf(message, sizeof message, "method not found: %s", name);
  tsp_trap(message);
}
