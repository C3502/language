/*
 * Checked 64-bit integer arithmetic, IEEE-754 float operations, traps, and
 * value-to-string conversion.
 *
 * Integer overflow, division by zero, and INT64_MIN / -1 all call tsp_trap,
 * which prints `Trap: <message>` to stderr and exits with status 1.  Traps are
 * process-fatal by design and can never be caught by user try/catch blocks.
 */

#include "tsp_runtime.h"

_Noreturn void tsp_trap(const char *msg) {
  fprintf(stderr, "Trap: %s\n", msg);
  fflush(stderr);
  exit(1);
}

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
  if (__builtin_add_overflow(expect_int(a), expect_int(b), &result)) {
    tsp_trap("integer overflow in addition");
  }
  return tsp_int(result);
}

TspValue tsp_isub(TspValue a, TspValue b) {
  int64_t result = 0;
  if (__builtin_sub_overflow(expect_int(a), expect_int(b), &result)) {
    tsp_trap("integer overflow in subtraction");
  }
  return tsp_int(result);
}

TspValue tsp_imul(TspValue a, TspValue b) {
  int64_t result = 0;
  if (__builtin_mul_overflow(expect_int(a), expect_int(b), &result)) {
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
      if (__builtin_mul_overflow(result, base, &next)) {
        tsp_trap("integer overflow in exponentiation");
      }
      result = next;
    }
    exponent >>= 1;
    if (exponent > 0) {
      int64_t next = 0;
      if (__builtin_mul_overflow(base, base, &next)) {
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
  return tsp_float(pow(expect_double(a), expect_double(b)));
}

TspValue tsp_fneg(TspValue a) {
  return tsp_float(-expect_double(a));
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

static void format_double(double value, char *buf, size_t capacity) {
  if (isnan(value)) {
    snprintf(buf, capacity, "NaN");
    return;
  }
  if (isinf(value)) {
    snprintf(buf, capacity, value < 0 ? "-Infinity" : "Infinity");
    return;
  }
  if (value == 0.0) {
    snprintf(buf, capacity, "0");
    return;
  }
  snprintf(buf, capacity, "%.15g", value);
  if (strtod(buf, NULL) != value) {
    snprintf(buf, capacity, "%.16g", value);
    if (strtod(buf, NULL) != value) {
      snprintf(buf, capacity, "%.17g", value);
    }
  }
}

static void append_text(char *buf, size_t capacity, size_t *used,
                        const char *text) {
  while (*text != '\0' && *used + 1 < capacity) {
    buf[*used] = *text;
    (*used)++;
    text++;
  }
  buf[*used] = '\0';
}

static void append_char(char *buf, size_t capacity, size_t *used, char ch) {
  if (*used + 1 < capacity) {
    buf[*used] = ch;
    (*used)++;
  }
  buf[*used] = '\0';
}

static void format_value_into(TspValue value, char *buf, size_t capacity,
                              size_t *used) {
  char scratch[64];
  switch (value.tag) {
    case TSP_VAL_UNDEFINED:
      append_text(buf, capacity, used, "undefined");
      return;
    case TSP_VAL_NULL:
      append_text(buf, capacity, used, "null");
      return;
    case TSP_VAL_BOOL:
      append_text(buf, capacity, used, value.as.b ? "true" : "false");
      return;
    case TSP_VAL_INT:
      snprintf(scratch, sizeof scratch, "%" PRId64, value.as.i);
      append_text(buf, capacity, used, scratch);
      return;
    case TSP_VAL_FLOAT:
      format_double(value.as.f, scratch, sizeof scratch);
      append_text(buf, capacity, used, scratch);
      return;
    case TSP_VAL_OBJ:
      break;
  }
  if (value.as.obj == NULL) {
    append_text(buf, capacity, used, "undefined");
    return;
  }
  TspHeader *header = value.as.obj;
  switch (header->kind) {
    case TSP_OBJ_STRING: {
      TspString *string = (TspString *)header;
      for (size_t i = 0; i < string->byte_len; i++) {
        append_char(buf, capacity, used, string->bytes[i]);
      }
      return;
    }
    case TSP_OBJ_ENUM: {
      TspEnum *enumeration = (TspEnum *)header;
      append_text(buf, capacity, used, enumeration->meta->name);
      append_char(buf, capacity, used, '.');
      if (enumeration->variant < enumeration->meta->variant_count) {
        append_text(buf, capacity, used,
                    enumeration->meta->variant_names[enumeration->variant]);
      }
      if (enumeration->payload_count > 0) {
        append_char(buf, capacity, used, '(');
        for (uint32_t i = 0; i < enumeration->payload_count; i++) {
          if (i > 0) {
            append_text(buf, capacity, used, ", ");
          }
          format_value_into(enumeration->payload[i], buf, capacity, used);
        }
        append_char(buf, capacity, used, ')');
      }
      return;
    }
    case TSP_OBJ_ARRAY: {
      TspArray *array = (TspArray *)header;
      append_char(buf, capacity, used, '[');
      for (uint32_t i = 0; i < array->length; i++) {
        if (i > 0) {
          append_text(buf, capacity, used, ", ");
        }
        format_value_into(array->items[i], buf, capacity, used);
      }
      append_char(buf, capacity, used, ']');
      return;
    }
    case TSP_OBJ_TUPLE: {
      TspTuple *tuple = (TspTuple *)header;
      append_char(buf, capacity, used, '[');
      for (uint32_t i = 0; i < tuple->length; i++) {
        if (i > 0) {
          append_text(buf, capacity, used, ", ");
        }
        format_value_into(tuple->items[i], buf, capacity, used);
      }
      append_char(buf, capacity, used, ']');
      return;
    }
    case TSP_OBJ_OBJECT: {
      TspObject *object = (TspObject *)header;
      append_text(buf, capacity, used, object->meta->name);
      return;
    }
    case TSP_OBJ_ERROR: {
      TspError *error = (TspError *)header;
      format_value_into(error->name, buf, capacity, used);
      append_text(buf, capacity, used, ": ");
      format_value_into(error->message, buf, capacity, used);
      return;
    }
    case TSP_OBJ_CLASS: {
      TspClass *class_value = (TspClass *)header;
      append_text(buf, capacity, used, "[class ");
      append_text(buf, capacity, used, class_value->meta->name);
      append_char(buf, capacity, used, ']');
      return;
    }
    case TSP_OBJ_BUILTIN: {
      TspBuiltin *builtin = (TspBuiltin *)header;
      append_text(buf, capacity, used, builtin->name);
      if (builtin->member != NULL) {
        append_char(buf, capacity, used, '.');
        append_text(buf, capacity, used, builtin->member);
      }
      return;
    }
    case TSP_OBJ_CLOSURE:
    case TSP_OBJ_BOUND_METHOD:
      append_text(buf, capacity, used, "[Function]");
      return;
    case TSP_OBJ_BOX:
      append_text(buf, capacity, used, "[Box]");
      return;
    case TSP_OBJ_ITERATOR:
      append_text(buf, capacity, used, "[Iterator]");
      return;
    case TSP_OBJ_GENERATOR:
      append_text(buf, capacity, used, "[Generator]");
      return;
    case TSP_OBJ_PROMISE:
      append_text(buf, capacity, used, "[Promise]");
      return;
    case TSP_OBJ_MAP:
      append_text(buf, capacity, used, "[Map]");
      return;
    case TSP_OBJ_SET:
      append_text(buf, capacity, used, "[Set]");
      return;
    case TSP_OBJ_REACTION:
      append_text(buf, capacity, used, "[Reaction]");
      return;
  }
  append_text(buf, capacity, used, "[Object]");
}

TspValue tsp_to_string(TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL &&
      value.as.obj->kind == TSP_OBJ_STRING) {
    return value;
  }
  char buffer[512];
  size_t used = 0;
  buffer[0] = '\0';
  format_value_into(value, buffer, sizeof buffer, &used);
  return tsp_str_from_literal(buffer, used);
}

const char *tsp_value_to_cstr(TspValue value) {
  if (value.tag == TSP_VAL_OBJ && value.as.obj != NULL &&
      value.as.obj->kind == TSP_OBJ_STRING) {
    return ((TspString *)value.as.obj)->bytes;
  }
  static char ring[4][1024];
  static int slot = 0;
  char *buffer = ring[slot];
  slot = (slot + 1) % 4;
  size_t used = 0;
  buffer[0] = '\0';
  format_value_into(value, buffer, sizeof ring[0], &used);
  return buffer;
}

TspValue tsp_unsupported(const char *what) {
  char buffer[256];
  snprintf(buffer, sizeof buffer, "unsupported: %s", what);
  tsp_trap(buffer);
}
