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
    buffer = (char *)tsp_buf_alloc_atomic(size);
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
