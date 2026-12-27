/*
 * Math standard library bridge: the `Math` namespace and the top-level
 * `std/math` functions.  Behaviour mirrors the JavaScript runtime's
 * `__tsp_math` object, including Int-preserving `absolute`, `sign`,
 * `minimum`, `maximum`, `clamp`, and integer `random` bounds.
 */

#include "tsp_runtime.h"
#include <time.h>

static bool tsp_math_number(TspValue value, double *out) {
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

static bool tsp_math_all_int(uint32_t argc, TspValue *args) {
  for (uint32_t i = 0; i < argc; i++) {
    if (args[i].tag != TSP_VAL_INT) {
      return false;
    }
  }
  return true;
}

static TspValue tsp_math_absolute(TspValue value) {
  if (value.tag == TSP_VAL_INT) {
    if (value.as.i == INT64_MIN) {
      tsp_trap("Int absolute value overflow");
    }
    return tsp_int(value.as.i < 0 ? -value.as.i : value.as.i);
  }
  double number = 0.0;
  if (!tsp_math_number(value, &number)) {
    tsp_trap("absolute expects a number");
  }
  return tsp_float(fabs(number));
}

static TspValue tsp_math_minimum(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    return tsp_float(INFINITY);
  }
  if (tsp_math_all_int(argc, args)) {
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
    if (!tsp_math_number(args[i], &number)) {
      tsp_trap("minimum expects numbers");
    }
    result = tsp_rt_math_minimum(result, number);
  }
  return tsp_float(result);
}

static TspValue tsp_math_maximum(uint32_t argc, TspValue *args) {
  if (argc == 0) {
    return tsp_float(-INFINITY);
  }
  if (tsp_math_all_int(argc, args)) {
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
    if (!tsp_math_number(args[i], &number)) {
      tsp_trap("maximum expects numbers");
    }
    result = tsp_rt_math_maximum(result, number);
  }
  return tsp_float(result);
}

static TspValue tsp_math_clamp(uint32_t argc, TspValue *args) {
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
  if (!tsp_math_number(args[0], &value) ||
      !tsp_math_number(args[1], &minimum) ||
      !tsp_math_number(args[2], &maximum)) {
    tsp_trap("clamp expects numbers");
  }
  if (minimum > maximum) {
    tsp_trap("clamp minimum is greater than maximum");
  }
  double clamped = 0.0;
  TspRtStatus status = tsp_rt_math_clamp_f64(value, minimum, maximum,
                                             &clamped);
  if (status == TSP_RT_OUT_OF_RANGE) {
    tsp_trap("clamp minimum is greater than maximum");
  }
  if (status != TSP_RT_OK) {
    tsp_trapf("clamp failed with status %d", (int)status);
  }
  return tsp_float(clamped);
}

static uint64_t tsp_math_random53(void) {
  static bool seeded = false;
  if (!seeded) {
    seeded = true;
    srand((unsigned)time(NULL) ^
          (unsigned)((uintptr_t)&seeded >> 4 & 0xFFFFu));
  }
  uint64_t hi = (uint64_t)(unsigned long)rand();
  uint64_t mid = (uint64_t)(unsigned long)rand();
  uint64_t lo = (uint64_t)(unsigned long)rand();
  uint64_t mixed = hi * UINT64_C(0x9E3779B97F4A7C15) ^
                   mid * UINT64_C(0xBF58476D1CE4E5B9) ^
                   lo * UINT64_C(0x94D049BB133111EB);
  return mixed & ((UINT64_C(1) << 53) - 1u);
}

static uint64_t tsp_math_random64(void) {
  static bool seeded = false;
  if (!seeded) {
    seeded = true;
    srand((unsigned)time(NULL) ^
          (unsigned)((uintptr_t)&seeded >> 4 & 0xFFFFu));
  }
  uint64_t hi = (uint64_t)(unsigned long)rand();
  uint64_t mid = (uint64_t)(unsigned long)rand();
  uint64_t lo = (uint64_t)(unsigned long)rand();
  return hi * UINT64_C(0x9E3779B97F4A7C15) ^
         mid * UINT64_C(0xBF58476D1CE4E5B9) ^
         lo * UINT64_C(0x94D049BB133111EB) ^
         ((uint64_t)(unsigned long)rand() << 32);
}

static TspValue tsp_math_unary(const char *name, uint32_t argc,
                               TspValue *args) {
  double value = 0.0;
  if (argc == 0 || !tsp_math_number(args[0], &value)) {
    tsp_trap("math function expects a number");
  }
  if (strcmp(name, "floor") == 0) {
    return tsp_float(floor(value));
  }
  if (strcmp(name, "ceiling") == 0 || strcmp(name, "ceil") == 0) {
    return tsp_float(ceil(value));
  }
  if (strcmp(name, "round") == 0) {
    if (!isfinite(value)) {
      return tsp_float(value);
    }
    if (value == 0.0) {
      return tsp_float(value);
    }
    double base = floor(value);
    double fraction = value - base;
    double rounded = fraction >= 0.5 ? base + 1.0 : base;
    if (rounded == 0.0 && value < 0.0) {
      return tsp_float(-0.0);
    }
    return tsp_float(rounded);
  }
  if (strcmp(name, "truncate") == 0 || strcmp(name, "trunc") == 0) {
    return tsp_float(trunc(value));
  }
  if (strcmp(name, "squareRoot") == 0 || strcmp(name, "sqrt") == 0) {
    return tsp_float(sqrt(value));
  }
  if (strcmp(name, "cubeRoot") == 0 || strcmp(name, "cbrt") == 0) {
    return tsp_float(cbrt(value));
  }
  if (strcmp(name, "exponential") == 0 || strcmp(name, "exp") == 0) {
    return tsp_float(exp(value));
  }
  if (strcmp(name, "exponentialMinusOne") == 0) {
    return tsp_float(expm1(value));
  }
  if (strcmp(name, "naturalLogarithm") == 0 || strcmp(name, "log") == 0) {
    return tsp_float(log(value));
  }
  if (strcmp(name, "naturalLogarithmOnePlus") == 0) {
    return tsp_float(log1p(value));
  }
  if (strcmp(name, "logarithm2") == 0 || strcmp(name, "log2") == 0) {
    return tsp_float(log2(value));
  }
  if (strcmp(name, "logarithm10") == 0 || strcmp(name, "log10") == 0) {
    return tsp_float(log10(value));
  }
  if (strcmp(name, "sine") == 0 || strcmp(name, "sin") == 0) {
    return tsp_float(sin(value));
  }
  if (strcmp(name, "cosine") == 0 || strcmp(name, "cos") == 0) {
    return tsp_float(cos(value));
  }
  if (strcmp(name, "tangent") == 0 || strcmp(name, "tan") == 0) {
    return tsp_float(tan(value));
  }
  if (strcmp(name, "arcSine") == 0 || strcmp(name, "asin") == 0) {
    return tsp_float(asin(value));
  }
  if (strcmp(name, "arcCosine") == 0 || strcmp(name, "acos") == 0) {
    return tsp_float(acos(value));
  }
  if (strcmp(name, "arcTangent") == 0 || strcmp(name, "atan") == 0) {
    return tsp_float(atan(value));
  }
  if (strcmp(name, "hyperbolicSine") == 0 || strcmp(name, "sinh") == 0) {
    return tsp_float(sinh(value));
  }
  if (strcmp(name, "hyperbolicCosine") == 0 || strcmp(name, "cosh") == 0) {
    return tsp_float(cosh(value));
  }
  if (strcmp(name, "hyperbolicTangent") == 0 || strcmp(name, "tanh") == 0) {
    return tsp_float(tanh(value));
  }
  if (strcmp(name, "inverseHyperbolicSine") == 0 ||
      strcmp(name, "asinh") == 0) {
    return tsp_float(asinh(value));
  }
  if (strcmp(name, "inverseHyperbolicCosine") == 0 ||
      strcmp(name, "acosh") == 0) {
    return tsp_float(acosh(value));
  }
  if (strcmp(name, "inverseHyperbolicTangent") == 0 ||
      strcmp(name, "atanh") == 0) {
    return tsp_float(atanh(value));
  }
  if (strcmp(name, "sign") == 0) {
    if (argc > 0 && args[0].tag == TSP_VAL_INT) {
      return tsp_int(args[0].as.i < 0 ? -1 : (args[0].as.i > 0 ? 1 : 0));
    }
    return tsp_float(tsp_rt_math_sign(value));
  }
  tsp_trap("unknown math function");
}

static bool tsp_math_name(const char *name, const char **out) {
  if (strncmp(name, "Math.", 5u) == 0) {
    *out = name + 5;
    return true;
  }
  static const char *const names[] = {
      "getPi",
      "getEulerNumber",
      "getNaturalLogarithmOf2",
      "getNaturalLogarithmOf10",
      "getLogarithm2OfE",
      "getLogarithm10OfE",
      "getSquareRootOf2",
      "getSquareRootOfHalf",
      "absolute",
      "abs",
      "minimum",
      "min",
      "maximum",
      "max",
      "clamp",
      "floor",
      "ceiling",
      "ceil",
      "round",
      "truncate",
      "trunc",
      "squareRoot",
      "sqrt",
      "cubeRoot",
      "cbrt",
      "sign",
      "power",
      "pow",
      "hypotenuse",
      "hypot",
      "sumPrecise",
      "exponential",
      "exp",
      "exponentialMinusOne",
      "naturalLogarithm",
      "log",
      "naturalLogarithmOnePlus",
      "logarithm2",
      "log2",
      "logarithm10",
      "log10",
      "sine",
      "sin",
      "cosine",
      "cos",
      "tangent",
      "tan",
      "arcSine",
      "asin",
      "arcCosine",
      "acos",
      "arcTangent",
      "atan",
      "arcTangent2",
      "atan2",
      "hyperbolicSine",
      "sinh",
      "hyperbolicCosine",
      "cosh",
      "hyperbolicTangent",
      "tanh",
      "inverseHyperbolicSine",
      "asinh",
      "inverseHyperbolicCosine",
      "acosh",
      "inverseHyperbolicTangent",
      "atanh",
      "random",
      "clz32",
      "imul",
  };
  for (size_t i = 0; i < sizeof names / sizeof names[0]; i++) {
    if (strcmp(name, names[i]) == 0) {
      *out = name;
      return true;
    }
  }
  return false;
}

static TspValue tsp_math_dispatch(const char *name, uint32_t argc,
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
  if (strcmp(name, "absolute") == 0 || strcmp(name, "abs") == 0) {
    if (argc == 0) {
      tsp_trap("absolute expects a value");
    }
    return tsp_math_absolute(args[0]);
  }
  if (strcmp(name, "minimum") == 0 || strcmp(name, "min") == 0) {
    return tsp_math_minimum(argc, args);
  }
  if (strcmp(name, "maximum") == 0 || strcmp(name, "max") == 0) {
    return tsp_math_maximum(argc, args);
  }
  if (strcmp(name, "clamp") == 0) {
    return tsp_math_clamp(argc, args);
  }
  if (strcmp(name, "power") == 0 || strcmp(name, "pow") == 0) {
    double base = 0.0;
    double exponent = 0.0;
    if (argc < 2 || !tsp_math_number(args[0], &base) ||
        !tsp_math_number(args[1], &exponent)) {
      tsp_trap("power expects two numbers");
    }
    return tsp_float(tsp_rt_math_pow(base, exponent));
  }
  if (strcmp(name, "hypotenuse") == 0 || strcmp(name, "hypot") == 0) {
    double sum = 0.0;
    bool has_infinity = false;
    bool has_nan = false;
    for (uint32_t i = 0; i < argc; i++) {
      double number = 0.0;
      if (!tsp_math_number(args[i], &number)) {
        tsp_trap("hypotenuse expects numbers");
      }
      if (isinf(number)) {
        has_infinity = true;
      } else if (isnan(number)) {
        has_nan = true;
      } else {
        sum = hypot(sum, number);
      }
    }
    if (has_infinity) {
      return tsp_float(INFINITY);
    }
    if (has_nan) {
      return tsp_float(NAN);
    }
    return tsp_float(sum);
  }
  if (strcmp(name, "sumPrecise") == 0) {
    if (argc == 0) {
      tsp_trap("sumPrecise expects an iterable");
    }
    TspValue items = tsp_iterable_to_array(args[0]);
    TspArray *array = (TspArray *)items.as.obj;
    double *numbers = NULL;
    if (array->length > 0) {
      numbers = (double *)tsp_buf_alloc_atomic(
          tsp_size_mul(sizeof(double), (size_t)array->length));
      if (numbers == NULL) {
        tsp_trap("out of memory");
      }
    }
    for (uint32_t i = 0; i < array->length; i++) {
      if (!tsp_math_number(array->items[i], &numbers[i])) {
        tsp_buf_free_atomic_accounted(
            numbers,
            tsp_size_mul(sizeof(double), (size_t)array->length));
        tsp_trap("sumPrecise expects numbers");
      }
    }
    double sum = 0.0;
    TspRtStatus status =
        tsp_rt_math_sum_precise(numbers, array->length, &sum);
    tsp_buf_free_atomic_accounted(
        numbers, tsp_size_mul(sizeof(double), (size_t)array->length));
    if (status != TSP_RT_OK) {
      tsp_trapf("sumPrecise failed with status %d", (int)status);
    }
    return tsp_float(sum);
  }
  if (strcmp(name, "arcTangent2") == 0 || strcmp(name, "atan2") == 0) {
    double y = 0.0;
    double x = 0.0;
    if (argc < 2 || !tsp_math_number(args[0], &y) ||
        !tsp_math_number(args[1], &x)) {
      tsp_trap("arcTangent2 expects two numbers");
    }
    return tsp_float(atan2(y, x));
  }
  if (strcmp(name, "random") == 0) {
    if (argc == 0) {
      return tsp_float((double)tsp_math_random53() / 9007199254740992.0);
    }
    if (argc < 2 || args[0].tag != TSP_VAL_INT ||
        args[1].tag != TSP_VAL_INT) {
      tsp_trap("random expects two Int arguments");
    }
    int64_t low = args[0].as.i;
    int64_t high = args[1].as.i;
    if (low > high) {
      tsp_trap("random minimum is greater than maximum");
    }
    uint64_t span = (uint64_t)high - (uint64_t)low;
    if (span == UINT64_MAX) {
      return tsp_int((int64_t)tsp_math_random64());
    }
    uint64_t bound = span + 1u;
    uint64_t threshold = (uint64_t)(0u - bound) % bound;
    uint64_t sample;
    do {
      sample = tsp_math_random64();
    } while (sample < threshold);
    uint64_t offset = sample % bound;
    return tsp_int((int64_t)((uint64_t)low + offset));
  }
  if (strcmp(name, "clz32") == 0) {
    if (argc == 0 || args[0].tag != TSP_VAL_INT) {
      tsp_trap("clz32 expects an Int");
    }
    uint32_t value = (uint32_t)(uint64_t)args[0].as.i;
    uint32_t count = 0;
    if (value == 0) {
      count = 32;
    } else {
      while ((value & 0x80000000u) == 0) {
        value <<= 1;
        count++;
      }
    }
    return tsp_int((int64_t)count);
  }
  if (strcmp(name, "imul") == 0) {
    if (argc < 2 || args[0].tag != TSP_VAL_INT ||
        args[1].tag != TSP_VAL_INT) {
      tsp_trap("imul expects two Int arguments");
    }
    uint32_t left = (uint32_t)(uint64_t)args[0].as.i;
    uint32_t right = (uint32_t)(uint64_t)args[1].as.i;
    int32_t product = (int32_t)(left * right);
    return tsp_int((int64_t)product);
  }
  return tsp_math_unary(name, argc, args);
}
TspValue tsp_math_call(const char *name, uint32_t argc, TspValue *args) {
  const char *math_name = NULL;
  if (tsp_math_name(name, &math_name)) return tsp_math_dispatch(math_name, argc, args);
  tsp_trapf("unknown Math builtin: %s", name);
}
