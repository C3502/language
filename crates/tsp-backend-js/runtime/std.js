// ----- Compact standard library -----

function __tsp_parse_int(text, radix) {
  if (typeof text !== "string") __tsp_trap("Int.parse expects a String");
  let source = text.trim();
  if (source.length === 0) throw new Error("Int.parse: empty string");
  let negative = false;
  if (source[0] === "+" || source[0] === "-") {
    negative = source[0] === "-";
    source = source.slice(1);
  }
  if (source.length === 0) throw new Error("Int.parse: missing digits");
  const base = BigInt(radix);
  let value = 0n;
  for (const character of source) {
    const digit = parseInt(character, 36);
    if (Number.isNaN(digit) || digit >= radix) {
      throw new Error(`Int.parse: invalid digit "${character}"`);
    }
    value = value * base + BigInt(digit);
    if (value > __TSP_I64_MAX + 1n) throw new Error("Int.parse: value out of range");
  }
  if (negative) value = -value;
  if (value < __TSP_I64_MIN || value > __TSP_I64_MAX) {
    throw new Error("Int.parse: value out of range");
  }
  return value;
}

const __tsp_console = {
  info(...values) {
    globalThis.console.log(...values.map(__tsp_str));
  },
  log(...values) {
    globalThis.console.log(...values.map(__tsp_str));
  },
  warn(...values) {
    globalThis.console.warn(...values.map(__tsp_str));
  },
  error(...values) {
    globalThis.console.error(...values.map(__tsp_str));
  },
};

const __tsp_int_namespace = {
  getMinValue() {
    return __TSP_I64_MIN;
  },
  getMaxValue() {
    return __TSP_I64_MAX;
  },
  parse(text, radix = 10n) {
    const base = __tsp_int_count(radix, "radix");
    if (base < 2 || base > 36) __tsp_trap(`radix ${base} is out of range 2..36`);
    return new Promise((resolve, reject) => {
      try {
        resolve(__tsp_parse_int(text, base));
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  },
};

const __tsp_float_namespace = {
  getEpsilon() {
    return Number.EPSILON;
  },
  getMinValue() {
    return Number.MIN_VALUE;
  },
  getMaxValue() {
    return Number.MAX_VALUE;
  },
  getNan() {
    return NaN;
  },
  getNaN() {
    return NaN;
  },
  getPositiveInfinity() {
    return Infinity;
  },
  getNegativeInfinity() {
    return -Infinity;
  },
  parse(text) {
    if (typeof text !== "string") __tsp_trap("Float.parse expects a String");
    return new Promise((resolve, reject) => {
      const trimmed = text.trim();
      if (trimmed.length === 0) {
        reject(new Error("Float.parse: empty string"));
        return;
      }
      if (!/^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$/.test(trimmed)) {
        reject(new Error(`Float.parse: invalid float "${text}"`));
        return;
      }
      resolve(Number(trimmed));
    });
  },
};

const __tsp_array_namespace = {
  from(items, mapper) {
    const values = __tsp_to_array(items);
    if (mapper === undefined) return values;
    const mapped = values.map((value, index) =>
      typeof mapper === "function" ? mapper(value, BigInt(index)) : value
    );
    if (mapped.some((value) => value !== null && typeof value === "object" && typeof value.then === "function")) {
      return Promise.all(mapped);
    }
    return mapped;
  },
};

function __tsp_map_constructor(iterable) {
  return new __TspMap(iterable);
}

function __tsp_set_constructor(iterable) {
  return new __TspSet(iterable);
}

const __tsp_promise_namespace = globalThis.Promise;
if (typeof __tsp_promise_namespace.withResolvers !== "function") {
  __tsp_promise_namespace.withResolvers = function withResolvers() {
    let resolve;
    let reject;
    const promise = new Promise((onResolve, onReject) => {
      resolve = onResolve;
      reject = onReject;
    });
    return { promise, resolve, reject };
  };
}

function __tsp_error_constructor(message, cause) {
  const error = new globalThis.Error(message === undefined ? "" : __tsp_str(message));
  error.name = "Error";
  if (cause !== undefined) error.cause = cause;
  return error;
}
__tsp_error_constructor.prototype = globalThis.Error.prototype;

function __tsp_minimum(...values) {
  if (values.length === 0) return Infinity;
  if (values.some((value) => typeof value === "number" && Number.isNaN(value))) return NaN;
  let result = values[0];
  for (let index = 1; index < values.length; index += 1) {
    const candidate = values[index];
    if (
      __tsp_cmp(candidate, result) < 0 ||
      (candidate === 0 && result === 0 && Object.is(candidate, -0) && !Object.is(result, -0))
    ) {
      result = candidate;
    }
  }
  return result;
}

function __tsp_maximum(...values) {
  if (values.length === 0) return -Infinity;
  if (values.some((value) => typeof value === "number" && Number.isNaN(value))) return NaN;
  let result = values[0];
  for (let index = 1; index < values.length; index += 1) {
    const candidate = values[index];
    if (
      __tsp_cmp(candidate, result) > 0 ||
      (candidate === 0 && result === 0 && Object.is(candidate, 0) && Object.is(result, -0))
    ) {
      result = candidate;
    }
  }
  return result;
}

const __tsp_math = {
  getEulerNumber() {
    return Math.E;
  },
  getPi() {
    return Math.PI;
  },
  getNaturalLogarithmOf2() {
    return Math.LN2;
  },
  getNaturalLogarithmOf10() {
    return Math.LN10;
  },
  getLogarithm2OfE() {
    return Math.LOG2E;
  },
  getLogarithm10OfE() {
    return Math.LOG10E;
  },
  getSquareRootOf2() {
    return Math.SQRT2;
  },
  getSquareRootOfHalf() {
    return Math.SQRT1_2;
  },
  absolute(value) {
    return typeof value === "bigint" ? (value < 0n ? __tsp_ineg(value) : value) : Math.abs(value);
  },
  sign(value) {
    if (typeof value === "bigint") return value < 0n ? -1n : value > 0n ? 1n : 0n;
    return Math.sign(value);
  },
  minimum: __tsp_minimum,
  maximum: __tsp_maximum,
  clamp(value, minimum, maximum) {
    if (__tsp_cmp(minimum, maximum) > 0) __tsp_trap("clamp minimum is greater than maximum");
    return __tsp_maximum(minimum, __tsp_minimum(maximum, value));
  },
  ceiling(value) {
    return Math.ceil(value);
  },
  floor(value) {
    return Math.floor(value);
  },
  round(value) {
    return Math.round(value);
  },
  truncate(value) {
    return Math.trunc(value);
  },
  power(base, exponent) {
    return Math.pow(base, exponent);
  },
  squareRoot(value) {
    return Math.sqrt(value);
  },
  cubeRoot(value) {
    return Math.cbrt(value);
  },
  hypotenuse(...values) {
    return Math.hypot(...values);
  },
  sumPrecise(items) {
    let sum = 0;
    __tsp_iterate(items, (value) => {
      sum += Number(value);
    });
    return sum;
  },
  exponential(value) {
    return Math.exp(value);
  },
  exponentialMinusOne(value) {
    return Math.expm1(value);
  },
  naturalLogarithm(value) {
    return Math.log(value);
  },
  naturalLogarithmOnePlus(value) {
    return Math.log1p(value);
  },
  logarithm2(value) {
    return Math.log2(value);
  },
  logarithm10(value) {
    return Math.log10(value);
  },
  sine(value) {
    return Math.sin(value);
  },
  cosine(value) {
    return Math.cos(value);
  },
  tangent(value) {
    return Math.tan(value);
  },
  arcSine(value) {
    return Math.asin(value);
  },
  arcCosine(value) {
    return Math.acos(value);
  },
  arcTangent(value) {
    return Math.atan(value);
  },
  arcTangent2(y, x) {
    return Math.atan2(y, x);
  },
  hyperbolicSine(value) {
    return Math.sinh(value);
  },
  hyperbolicCosine(value) {
    return Math.cosh(value);
  },
  hyperbolicTangent(value) {
    return Math.tanh(value);
  },
  inverseHyperbolicSine(value) {
    return Math.asinh(value);
  },
  inverseHyperbolicCosine(value) {
    return Math.acosh(value);
  },
  inverseHyperbolicTangent(value) {
    return Math.atanh(value);
  },
  random(minimum, maximum) {
    if (minimum === undefined) return Math.random();
    const low = __tsp_i64(minimum);
    const high = __tsp_i64(maximum);
    if (low > high) __tsp_trap("random minimum is greater than maximum");
    const range = high - low + 1n;
    const sample = BigInt(Math.floor(Math.random() * 9007199254740992));
    return low + (sample % range);
  },
};

