/*
 * Checked 64-bit integer arithmetic, IEEE-754 float operations, traps, and
 * value-to-string conversion.
 *
 * Integer overflow, division by zero, and INT64_MIN / -1 all call tsp_trap,
 * which prints `Trap: <message>` to stderr and exits with status 1.  Traps are
 * process-fatal by design and can never be caught by user try/catch blocks.
 */

#include "tsp_runtime.h"
#include <stdarg.h>

_Noreturn void tsp_trap(const char *msg) {
  fprintf(stderr, "Trap: %s\n", msg);
  fflush(stderr);
  exit(1);
}

_Noreturn void tsp_trapf(const char *format, ...) {
  char stack_buffer[256];
  va_list args;
  va_start(args, format);
  va_list copy;
  va_copy(copy, args);
  int needed = vsnprintf(stack_buffer, sizeof stack_buffer, format, args);
  va_end(args);
  if (needed < 0) {
    va_end(copy);
    tsp_trap("failed to format trap message");
  }
  size_t size = (size_t)needed + 1u;
  char *buffer = stack_buffer;
  if (size > sizeof stack_buffer) {
    buffer = (char *)malloc(size);
    if (buffer == NULL) {
      va_end(copy);
      tsp_trap("out of memory");
    }
    vsnprintf(buffer, size, format, copy);
  }
  va_end(copy);
  tsp_trap(buffer);
}

#if defined(__GNUC__) || defined(__clang__)
#define tsp_add_i64_overflow(a, b, out) __builtin_add_overflow((a), (b), (out))
#define tsp_sub_i64_overflow(a, b, out) __builtin_sub_overflow((a), (b), (out))
#define tsp_mul_i64_overflow(a, b, out) __builtin_mul_overflow((a), (b), (out))
#else
static bool tsp_add_i64_overflow_fallback(int64_t a, int64_t b,
                                          int64_t *out) {
  if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b)) {
    return true;
  }
  *out = a + b;
  return false;
}

static bool tsp_sub_i64_overflow_fallback(int64_t a, int64_t b,
                                          int64_t *out) {
  if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b)) {
    return true;
  }
  *out = a - b;
  return false;
}

static bool tsp_mul_i64_overflow_fallback(int64_t a, int64_t b,
                                          int64_t *out) {
  if (a == 0 || b == 0) {
    *out = 0;
    return false;
  }
  if ((a == -1 && b == INT64_MIN) || (b == -1 && a == INT64_MIN)) {
    return true;
  }
  uint64_t magnitude_a = a < 0 ? (uint64_t)(-(a + 1)) + 1u : (uint64_t)a;
  uint64_t magnitude_b = b < 0 ? (uint64_t)(-(b + 1)) + 1u : (uint64_t)b;
  bool negative = (a < 0) != (b < 0);
  uint64_t limit = negative ? (uint64_t)INT64_MAX + 1u : (uint64_t)INT64_MAX;
  if (magnitude_a > limit / magnitude_b) {
    return true;
  }
  uint64_t magnitude = magnitude_a * magnitude_b;
  if (negative) {
    *out = magnitude == (uint64_t)INT64_MAX + 1u ? INT64_MIN
                                                 : -(int64_t)magnitude;
  } else {
    *out = (int64_t)magnitude;
  }
  return false;
}

#define tsp_add_i64_overflow(a, b, out) \
  tsp_add_i64_overflow_fallback((a), (b), (out))
#define tsp_sub_i64_overflow(a, b, out) \
  tsp_sub_i64_overflow_fallback((a), (b), (out))
#define tsp_mul_i64_overflow(a, b, out) \
  tsp_mul_i64_overflow_fallback((a), (b), (out))
#endif

static int64_t expect_int(TspValue value) {
  if (value.tag != TSP_VAL_INT) {
    tsp_trap("expected an Int value");
  }
  return value.as.i;
}

static double expect_double(TspValue value) {
  if (value.tag == TSP_VAL_FLOAT) {
    return value.as.f;
  }
  if (value.tag == TSP_VAL_INT) {
    return (double)value.as.i;
  }
  tsp_trap("expected a Float value");
}

TspValue tsp_iadd(TspValue a, TspValue b) {
  int64_t result = 0;
  if (tsp_add_i64_overflow(expect_int(a), expect_int(b), &result)) {
    tsp_trap("integer overflow in addition");
  }
  return tsp_int(result);
}

TspValue tsp_isub(TspValue a, TspValue b) {
  int64_t result = 0;
  if (tsp_sub_i64_overflow(expect_int(a), expect_int(b), &result)) {
    tsp_trap("integer overflow in subtraction");
  }
  return tsp_int(result);
}

TspValue tsp_imul(TspValue a, TspValue b) {
  int64_t result = 0;
  if (tsp_mul_i64_overflow(expect_int(a), expect_int(b), &result)) {
    tsp_trap("integer overflow in multiplication");
  }
  return tsp_int(result);
}

TspValue tsp_idiv(TspValue a, TspValue b) {
  int64_t left = expect_int(a);
  int64_t right = expect_int(b);
  if (right == 0) {
    tsp_trap("division by zero");
  }
  if (left == INT64_MIN && right == -1) {
    tsp_trap("integer overflow in division");
  }
  return tsp_int(left / right);
}

TspValue tsp_irem(TspValue a, TspValue b) {
  int64_t left = expect_int(a);
  int64_t right = expect_int(b);
  if (right == 0) {
    tsp_trap("division by zero");
  }
  if (left == INT64_MIN && right == -1) {
    return tsp_int(0);
  }
  return tsp_int(left % right);
}

TspValue tsp_ipow(TspValue a, TspValue b) {
  int64_t base = expect_int(a);
  int64_t exponent = expect_int(b);
  if (exponent < 0) {
    tsp_trap("negative exponent in integer power");
  }
  int64_t result = 1;
  while (exponent > 0) {
    if ((exponent & 1) != 0) {
      int64_t next = 0;
      if (tsp_mul_i64_overflow(result, base, &next)) {
        tsp_trap("integer overflow in exponentiation");
      }
      result = next;
    }
    exponent >>= 1;
    if (exponent > 0) {
      int64_t next = 0;
      if (tsp_mul_i64_overflow(base, base, &next)) {
        tsp_trap("integer overflow in exponentiation");
      }
      base = next;
    }
  }
  return tsp_int(result);
}

TspValue tsp_ineg(TspValue a) {
  int64_t value = expect_int(a);
  if (value == INT64_MIN) {
    tsp_trap("integer overflow in negation");
  }
  return tsp_int(-value);
}

TspValue tsp_bitand(TspValue a, TspValue b) {
  uint64_t left = (uint64_t)expect_int(a);
  uint64_t right = (uint64_t)expect_int(b);
  return tsp_int((int64_t)(left & right));
}

TspValue tsp_bitor(TspValue a, TspValue b) {
  uint64_t left = (uint64_t)expect_int(a);
  uint64_t right = (uint64_t)expect_int(b);
  return tsp_int((int64_t)(left | right));
}

TspValue tsp_bitxor(TspValue a, TspValue b) {
  uint64_t left = (uint64_t)expect_int(a);
  uint64_t right = (uint64_t)expect_int(b);
  return tsp_int((int64_t)(left ^ right));
}

TspValue tsp_bitnot(TspValue a) {
  uint64_t value = (uint64_t)expect_int(a);
  return tsp_int((int64_t)(~value));
}

static uint32_t expect_shift_count(TspValue b) {
  int64_t count = expect_int(b);
  if (count < 0 || count >= 64) {
    tsp_trap("shift count out of range");
  }
  return (uint32_t)count;
}

TspValue tsp_shl(TspValue a, TspValue b) {
  uint64_t value = (uint64_t)expect_int(a);
  uint32_t shift = expect_shift_count(b);
  return tsp_int((int64_t)(value << shift));
}

TspValue tsp_shr(TspValue a, TspValue b) {
  int64_t value = expect_int(a);
  uint32_t shift = expect_shift_count(b);
  uint64_t bits = (uint64_t)value;
  if (value < 0) {
    bits = ~(~bits >> shift);
  } else {
    bits = bits >> shift;
  }
  return tsp_int((int64_t)bits);
}

TspValue tsp_ushr(TspValue a, TspValue b) {
  uint64_t value = (uint64_t)expect_int(a);
  uint32_t shift = expect_shift_count(b);
  return tsp_int((int64_t)(value >> shift));
}

TspValue tsp_fadd(TspValue a, TspValue b) {
  return tsp_float(expect_double(a) + expect_double(b));
}

TspValue tsp_fsub(TspValue a, TspValue b) {
  return tsp_float(expect_double(a) - expect_double(b));
}

TspValue tsp_fmul(TspValue a, TspValue b) {
  return tsp_float(expect_double(a) * expect_double(b));
}

TspValue tsp_fdiv(TspValue a, TspValue b) {
  return tsp_float(expect_double(a) / expect_double(b));
}

TspValue tsp_frem(TspValue a, TspValue b) {
  return tsp_float(fmod(expect_double(a), expect_double(b)));
}

TspValue tsp_fpow(TspValue a, TspValue b) {
  return tsp_float(tsp_rt_math_pow(expect_double(a), expect_double(b)));
}

TspValue tsp_fneg(TspValue a) {
  return tsp_float(-expect_double(a));
}

uint64_t tsp_float_hash_bits(double value) {
  if (isnan(value)) {
    return UINT64_C(0x7ff8000000000000);
  }
  if (value == 0.0) {
    return 0u;
  }
  uint64_t bits = 0;
  memcpy(&bits, &value, sizeof bits);
  return bits;
}

int64_t tsp_float_hash_code(double value) {
  uint64_t bits = tsp_float_hash_bits(value);
  uint64_t folded = bits ^ (bits >> 32);
  int64_t result = 0;
  memcpy(&result, &folded, sizeof result);
  return result;
}

bool tsp_truthy(TspValue value) {
  switch (value.tag) {
    case TSP_VAL_UNDEFINED:
    case TSP_VAL_NULL:
      return false;
    case TSP_VAL_BOOL:
      return value.as.b;
    case TSP_VAL_INT:
      return value.as.i != 0;
    case TSP_VAL_FLOAT:
      return value.as.f != 0.0 && !isnan(value.as.f);
    case TSP_VAL_OBJ:
      if (value.as.obj->kind == TSP_OBJ_STRING) {
        return ((TspString *)value.as.obj)->byte_len > 0;
      }
      return true;
  }
  return false;
}

// Formats a finite or non-finite double using the Rust runtime's ECMAScript
// `Number::toString` implementation, keeping JS and native output identical.
void tsp_format_ecmascript_double(double value, char *buf, size_t capacity) {
  TspRtBytes encoded = {0};
  TspRtStatus status = tsp_rt_float_to_string(value, &encoded);
  tsp_rt_format_result(status, encoded, buf, capacity, "Float.toString");
}

static void format_double(double value, char *buf, size_t capacity) {
  tsp_format_ecmascript_double(value, buf, capacity);
}

typedef struct {
  char *data;
  size_t length;
  size_t capacity;
} TspStrBuf;

static void tsp_sbuf_reserve(TspStrBuf *buf, size_t extra) {
  if (extra > SIZE_MAX - buf->length - 1u) {
    tsp_trap("string is too large");
  }
  size_t needed = buf->length + extra + 1u;
  if (needed <= buf->capacity) {
    return;
  }
  size_t next = buf->capacity == 0 ? 128u : buf->capacity;
  while (next < needed) {
    if (next > SIZE_MAX / 2u) {
      next = needed;
      break;
    }
    next *= 2u;
  }
  char *grown = (char *)realloc(buf->data, next);
  if (grown == NULL) {
    tsp_trap("out of memory");
  }
  tsp_gc_account_bytes(next - buf->capacity);
  buf->data = grown;
  buf->capacity = next;
}

static void tsp_sbuf_append(TspStrBuf *buf, const char *bytes, size_t len) {
  if (len == 0) {
    return;
  }
  tsp_sbuf_reserve(buf, len);
  memcpy(buf->data + buf->length, bytes, len);
  buf->length += len;
  buf->data[buf->length] = '\0';
}

static void tsp_sbuf_append_cstr(TspStrBuf *buf, const char *text) {
  tsp_sbuf_append(buf, text, strlen(text));
}

static void tsp_sbuf_append_char(TspStrBuf *buf, char ch) {
  tsp_sbuf_reserve(buf, 1u);
  buf->data[buf->length++] = ch;
  buf->data[buf->length] = '\0';
}

#define TSP_FORMAT_ACTIVE_MAX 64
static TspHeader *tsp_format_active[TSP_FORMAT_ACTIVE_MAX];
static size_t tsp_format_active_count = 0;

static bool tsp_format_enter(TspHeader *header) {
  for (size_t i = 0; i < tsp_format_active_count; i++) {
    if (tsp_format_active[i] == header) {
      return false;
    }
  }
  if (tsp_format_active_count >= TSP_FORMAT_ACTIVE_MAX) {
    return false;
  }
  tsp_format_active[tsp_format_active_count++] = header;
  return true;
}

static void tsp_format_leave(void) {
  if (tsp_format_active_count > 0) {
    tsp_format_active_count--;
  }
}

static void format_value_into(TspValue value, TspStrBuf *buf) {
  char scratch[64];
  switch (value.tag) {
    case TSP_VAL_UNDEFINED:
      tsp_sbuf_append_cstr(buf, "undefined");
      return;
    case TSP_VAL_NULL:
      tsp_sbuf_append_cstr(buf, "null");
      return;
    case TSP_VAL_BOOL:
      tsp_sbuf_append_cstr(buf, value.as.b ? "true" : "false");
      return;
    case TSP_VAL_INT:
      snprintf(scratch, sizeof scratch, "%" PRId64, value.as.i);
      tsp_sbuf_append_cstr(buf, scratch);
      return;
    case TSP_VAL_FLOAT:
      format_double(value.as.f, scratch, sizeof scratch);
      tsp_sbuf_append_cstr(buf, scratch);
      return;
    case TSP_VAL_OBJ:
      break;
  }
  if (value.as.obj == NULL) {
    tsp_sbuf_append_cstr(buf, "undefined");
    return;
  }
  TspHeader *header = value.as.obj;
  switch (header->kind) {
    case TSP_OBJ_STRING: {
      TspString *string = (TspString *)header;
      tsp_sbuf_append(buf, string->bytes, string->byte_len);
      return;
    }
    case TSP_OBJ_ENUM: {
      TspEnum *enumeration = (TspEnum *)header;
      tsp_sbuf_append_cstr(buf, enumeration->meta->name);
      tsp_sbuf_append_char(buf, '.');
      if (enumeration->variant < enumeration->meta->variant_count) {
        tsp_sbuf_append_cstr(
            buf, enumeration->meta->variant_names[enumeration->variant]);
      }
      if (enumeration->payload_count > 0) {
        tsp_sbuf_append_char(buf, '(');
        for (uint32_t i = 0; i < enumeration->payload_count; i++) {
          if (i > 0) {
            tsp_sbuf_append_cstr(buf, ", ");
          }
          format_value_into(enumeration->payload[i], buf);
        }
        tsp_sbuf_append_char(buf, ')');
      }
      return;
    }
    case TSP_OBJ_ARRAY: {
      TspArray *array = (TspArray *)header;
      if (!tsp_format_enter(header)) {
        tsp_sbuf_append_cstr(buf, "[Circular]");
        return;
      }
      tsp_sbuf_append_char(buf, '[');
      for (uint32_t i = 0; i < array->length; i++) {
        if (i > 0) {
          tsp_sbuf_append_cstr(buf, ", ");
        }
        format_value_into(array->items[i], buf);
      }
      tsp_sbuf_append_char(buf, ']');
      tsp_format_leave();
      return;
    }
    case TSP_OBJ_TUPLE: {
      TspTuple *tuple = (TspTuple *)header;
      if (!tsp_format_enter(header)) {
        tsp_sbuf_append_cstr(buf, "[Circular]");
        return;
      }
      tsp_sbuf_append_char(buf, '[');
      for (uint32_t i = 0; i < tuple->length; i++) {
        if (i > 0) {
          tsp_sbuf_append_cstr(buf, ", ");
        }
        format_value_into(tuple->items[i], buf);
      }
      tsp_sbuf_append_char(buf, ']');
      tsp_format_leave();
      return;
    }
    case TSP_OBJ_OBJECT: {
      if (tsp_has_instance_method(value, "toString") && tsp_format_enter(header)) {
        TspValue text = tsp_call_method(value, "toString", 0u, NULL);
        TspValue roots[1] = {text};
        TspRootFrame frame;
        tsp_gc_push_roots(&frame, roots, 1);
        if (tsp_is_obj_kind(roots[0], TSP_OBJ_STRING)) {
          TspString *string = (TspString *)roots[0].as.obj;
          tsp_sbuf_append(buf, string->bytes, string->byte_len);
        } else {
          format_value_into(roots[0], buf);
        }
        tsp_gc_pop_roots(&frame);
        tsp_format_leave();
        return;
      }
      tsp_sbuf_append_cstr(buf, "[object Object]");
      return;
    }
    case TSP_OBJ_ERROR: {
      TspError *error = (TspError *)header;
      format_value_into(error->name, buf);
      tsp_sbuf_append_cstr(buf, ": ");
      format_value_into(error->message, buf);
      return;
    }
    case TSP_OBJ_CLASS: {
      TspClass *class_value = (TspClass *)header;
      tsp_sbuf_append_cstr(buf, "[class ");
      tsp_sbuf_append_cstr(buf, class_value->meta->name);
      tsp_sbuf_append_char(buf, ']');
      return;
    }
    case TSP_OBJ_BUILTIN: {
      TspBuiltin *builtin = (TspBuiltin *)header;
      tsp_sbuf_append_cstr(buf, builtin->name);
      if (builtin->member != NULL) {
        tsp_sbuf_append_char(buf, '.');
        tsp_sbuf_append_cstr(buf, builtin->member);
      }
      return;
    }
    case TSP_OBJ_CLOSURE:
    case TSP_OBJ_BOUND_METHOD:
      tsp_sbuf_append_cstr(buf, "[Function]");
      return;
    case TSP_OBJ_BOX:
      tsp_sbuf_append_cstr(buf, "[Box]");
      return;
    case TSP_OBJ_ITERATOR:
      tsp_sbuf_append_cstr(buf, "[Iterator]");
      return;
    case TSP_OBJ_GENERATOR:
      tsp_sbuf_append_cstr(buf, "[Generator]");
      return;
    case TSP_OBJ_PROMISE:
      tsp_sbuf_append_cstr(buf, "[Promise]");
      return;
    case TSP_OBJ_MAP: {
      TspMap *map = (TspMap *)header;
      if (!tsp_format_enter(header)) {
        tsp_sbuf_append_cstr(buf, "[Circular]");
        return;
      }
      tsp_sbuf_append_cstr(buf, "Map(");
      bool first = true;
      for (uint32_t i = 0; i < map->count; i++) {
        if (!map->entries[i].alive) {
          continue;
        }
        if (!first) {
          tsp_sbuf_append_cstr(buf, ", ");
        }
        first = false;
        format_value_into(map->entries[i].key, buf);
        tsp_sbuf_append_cstr(buf, " => ");
        format_value_into(map->entries[i].value, buf);
      }
      tsp_sbuf_append_cstr(buf, ")");
      tsp_format_leave();
      return;
    }
    case TSP_OBJ_SET: {
      TspSet *set = (TspSet *)header;
      if (!tsp_format_enter(header)) {
        tsp_sbuf_append_cstr(buf, "[Circular]");
        return;
      }
      tsp_sbuf_append_cstr(buf, "Set(");
      bool first = true;
      for (uint32_t i = 0; i < set->count; i++) {
        if (!set->items[i].alive) {
          continue;
        }
        if (!first) {
          tsp_sbuf_append_cstr(buf, ", ");
        }
        first = false;
        format_value_into(set->items[i].value, buf);
      }
      tsp_sbuf_append_cstr(buf, ")");
      tsp_format_leave();
      return;
    }
    case TSP_OBJ_REACTION:
      tsp_sbuf_append_cstr(buf, "[Reaction]");
      return;
    case TSP_OBJ_DATE: {
      char iso[64];
      tsp_date_format_iso(((TspDate *)header)->milliseconds, iso, sizeof iso);
      tsp_sbuf_append_cstr(buf, iso);
      return;
    }
    case TSP_OBJ_REGEXP:
      tsp_sbuf_append_cstr(buf, "[RegExp]");
      return;
    case TSP_OBJ_ABORT_CONTROLLER:
      tsp_sbuf_append_cstr(buf, "[AbortController]");
      return;
    case TSP_OBJ_ABORT_SIGNAL:
      tsp_sbuf_append_cstr(buf, "[AbortSignal]");
      return;
    case TSP_OBJ_TIMER:
      tsp_sbuf_append_cstr(buf, "[Timer]");
      return;
    case TSP_OBJ_ABORT_LISTENER:
      tsp_sbuf_append_cstr(buf, "[AbortListener]");
      return;
  }
  tsp_sbuf_append_cstr(buf, "[Object]");
}

TspValue tsp_to_string(TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL &&
      value.as.obj->kind == TSP_OBJ_STRING) {
    return value;
  }
  TspStrBuf buffer = {NULL, 0, 0};
  format_value_into(value, &buffer);
  TspValue result = tsp_str_from_literal(
      buffer.data == NULL ? "" : buffer.data, buffer.length);
  tsp_gc_release_bytes(buffer.capacity);
  free(buffer.data);
  return result;
}

static TspValue tsp_cstr_arena = {TSP_VAL_UNDEFINED, {0}};
static bool tsp_cstr_arena_rooted = false;

static const char *tsp_cstr_keep(TspValue string_value) {
  if (!tsp_cstr_arena_rooted) {
    tsp_gc_add_root(&tsp_cstr_arena, 1);
    tsp_cstr_arena_rooted = true;
  }
  TspRootFrame frame;
  TspValue roots[2] = {string_value, tsp_cstr_arena};
  tsp_gc_push_roots(&frame, roots, 2);
  if (roots[1].tag != TSP_VAL_OBJ) {
    roots[1] = tsp_array_new(0u, NULL);
    tsp_cstr_arena = roots[1];
  }
  tsp_array_push(roots[1], roots[0]);
  const char *bytes = ((TspString *)roots[0].as.obj)->bytes;
  tsp_gc_pop_roots(&frame);
  return bytes;
}

const char *tsp_value_to_cstr(TspValue value) {
  return tsp_cstr_keep(tsp_to_string(value));
}

TspValue tsp_unsupported(const char *what) {
  tsp_trapf("unsupported: %s", what);
}
