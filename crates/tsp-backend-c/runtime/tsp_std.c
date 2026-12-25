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

TspValue tsp_std_error_new(const char *name, const char *message) {
  TspError *error = (TspError *)tsp_alloc(sizeof(TspError));
  error->header.kind = TSP_OBJ_ERROR;
  error->header.type_id = 0;
  error->name = tsp_undefined();
  error->message = tsp_undefined();
  error->cause = tsp_undefined();
  error->stack = tsp_undefined();
  TspValue error_value = tsp_obj(&error->header);
  TspValue roots[4] = {error_value, tsp_undefined(), tsp_undefined(),
                       tsp_undefined()};
  TspRootFrame frame;
  tsp_gc_push_roots(&frame, roots, 4);
  roots[1] = tsp_str_from_cstr(name);
  roots[2] = tsp_str_from_cstr(message);
  error->name = roots[1];
  error->message = roots[2];
  error->cause = tsp_undefined();
  size_t name_len = strlen(name);
  size_t message_len = strlen(message);
  size_t stack_len = name_len + (message_len > 0 ? message_len + 2u : 0u);
  if (stack_len == 0) {
    roots[3] = tsp_str_from_cstr("Error");
  } else {
    char *stack_text = (char *)malloc(stack_len + 1u);
    if (stack_text == NULL) {
      tsp_trap("out of memory");
    }
    memcpy(stack_text, name, name_len);
    if (message_len > 0) {
      stack_text[name_len] = ':';
      stack_text[name_len + 1u] = ' ';
      memcpy(stack_text + name_len + 2u, message, message_len);
    }
    stack_text[stack_len] = '\0';
    roots[3] = tsp_str_from_cstr(stack_text);
    free(stack_text);
  }
  error->stack = roots[3];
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
  tsp_str_write_utf8(text, stream);
  fputc('\n', stream);
  fflush(stream);
  return tsp_undefined();
}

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

static TspValue tsp_std_string_from_char_codes(uint32_t argc, TspValue *args) {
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

static TspValue tsp_std_string_from_code_points(uint32_t argc,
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
    tsp_gc_account_bytes(sizeof(TspValue) * (size_t)array->length);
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
    tsp_trapf("nested builtin member not supported: %s", name);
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
  size_t name_len = strlen(builtin->name);
  size_t member_len = builtin->member == NULL ? 0 : strlen(builtin->member);
  size_t method_len = strlen(name);
  if (name_len > SIZE_MAX - member_len - method_len - 3u) {
    tsp_trap("builtin name is too long");
  }
  char *full = (char *)malloc(name_len + member_len + method_len + 3u);
  if (full == NULL) {
    tsp_trap("out of memory");
  }
  if (builtin->member != NULL) {
    memcpy(full, builtin->name, name_len);
    full[name_len] = '.';
    memcpy(full + name_len + 1u, builtin->member, member_len);
    full[name_len + 1u + member_len] = '.';
    memcpy(full + name_len + member_len + 2u, name, method_len);
    full[name_len + member_len + method_len + 2u] = '\0';
  } else {
    memcpy(full, builtin->name, name_len);
    full[name_len] = '.';
    memcpy(full + name_len + 1u, name, method_len);
    full[name_len + method_len + 1u] = '\0';
  }
  TspValue result = tsp_call_builtin_name(full, argc, args);
  free(full);
  return result;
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
  if (strncmp(name, "JsonValue.", 10u) == 0 ||
      strncmp(name, "Json.", 5u) == 0) {
    return tsp_call_json_builtin(name, argc, args);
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
    return tsp_std_string_from_char_codes(argc, args);
  }
  if (strcmp(name, "String.fromCodePoint") == 0) {
    return tsp_std_string_from_code_points(argc, args);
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
  tsp_trapf("unknown standard library builtin: %s", name);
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

static TspValue tsp_std_string_method(TspValue object, const char *name,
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

TspValue tsp_call_primitive_method(TspValue object, const char *name,
                                   uint32_t argc, TspValue *args) {
  if (object.tag == TSP_VAL_INT) {
    if (strcmp(name, "hashCode") == 0) {
      return object;
    }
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
    if (strcmp(name, "hashCode") == 0) {
      return tsp_int(tsp_float_hash_code(value));
    }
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
      if (!isfinite(value)) {
        return tsp_str_from_cstr(isnan(value) ? "NaN"
                                              : (value < 0 ? "-Infinity"
                                                           : "Infinity"));
      }
      if (value <= -1e21 || value >= 1e21) {
        char formatted[64];
        tsp_format_ecmascript_double(value, formatted, sizeof formatted);
        return tsp_str_from_cstr(formatted);
      }
      char buffer[512];
      snprintf(buffer, sizeof buffer, "%.*f", (int)digits,
               value == 0.0 ? 0.0 : value);
      for (char *cursor = buffer; *cursor != '\0'; cursor++) {
        if (*cursor == ',') {
          *cursor = '.';
        }
      }
      return tsp_str_from_cstr(buffer);
    }
    if (strcmp(name, "equals") == 0 && argc > 0) {
      return tsp_bool(tsp_eq(object, args[0]));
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
  tsp_trapf("method not found: %s", name);
}
