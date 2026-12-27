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
  sumPrecise: __tsp_sum_precise,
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
    const span = high - low;
    const full = (1n << 64n) - 1n;
    if (span === full) return BigInt.asIntN(64, __tsp_random_u64());
    const bound = span + 1n;
    const modulus = 1n << 64n;
    const threshold = (modulus - bound) % bound;
    let sample;
    do {
      sample = __tsp_random_u64();
    } while (sample < threshold);
    return __tsp_i64(low + (sample % bound));
  },
};

function __tsp_random_u64() {
  const high = Math.floor(Math.random() * 0x100000000);
  const low = Math.floor(Math.random() * 0x100000000);
  return (BigInt(high) << 32n) | BigInt(low);
}


Object.assign(__tsp_std, __tsp_math);
__tsp_std.Math = __tsp_math;

function __tsp_sum_precise_add(accumulator, value) {
  if (!Number.isFinite(value) || value === 0) return;
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  const high = view.getUint32(0);
  const low = view.getUint32(4);
  const negative = (high >>> 31) !== 0;
  const exponent = (high >>> 20) & 0x7ff;
  const fraction = (BigInt(high & 0xfffff) << 32n) | BigInt(low);
  const mantissa = exponent === 0 ? fraction : fraction | (1n << 52n);
  const shift = exponent === 0 ? 0 : exponent - 1;
  const magnitude = mantissa << BigInt(shift);
  accumulator.value = negative
    ? accumulator.value - magnitude
    : accumulator.value + magnitude;
}

function __tsp_sum_precise_from_bigint(value) {
  if (value === 0n) return 0;
  const negative = value < 0n;
  const magnitude = negative ? -value : value;
  const bit_length = magnitude.toString(2).length;
  const sign_bit = negative ? 1n << 63n : 0n;
  // The accumulator is in units of 2^-1074. Every subnormal and every
  // normal with exponent -1022 is exact and already has the right bit layout.
  let bits = sign_bit | magnitude;
  if (bit_length > 53) {
    let shift = bit_length - 53;
    let significand = magnitude >> BigInt(shift);
    const round_bit = (magnitude >> BigInt(shift - 1)) & 1n;
    const sticky = (magnitude & ((1n << BigInt(shift - 1)) - 1n)) !== 0n;
    if (round_bit === 1n && (sticky || (significand & 1n) === 1n)) significand += 1n;
    if (significand === 1n << 53n) {
      significand >>= 1n;
      shift += 1;
    }
    const exponent = shift - 1022;
    if (exponent > 1023) return negative ? -Infinity : Infinity;
    bits = sign_bit | (BigInt(exponent + 1023) << 52n) |
      (significand & ((1n << 52n) - 1n));
  }
  const view = new DataView(new ArrayBuffer(8));
  view.setBigUint64(0, bits);
  return view.getFloat64(0);
}

function __tsp_sum_precise(items) {
  let state = "minus-zero";
  const accumulator = { value: 0n };
  __tsp_iterate(items, (value) => {
    if (state === "nan") return;
    const number = Number(value);
    if (Number.isNaN(number)) {
      state = "nan";
      return;
    }
    if (number === Infinity) {
      state = state === "minus-infinity" ? "nan" : "plus-infinity";
      return;
    }
    if (number === -Infinity) {
      state = state === "plus-infinity" ? "nan" : "minus-infinity";
      return;
    }
    if (state === "minus-zero" && !(number === 0 && Object.is(number, -0))) {
      state = "finite";
    }
    __tsp_sum_precise_add(accumulator, number);
  });
  if (state === "nan") return NaN;
  if (state === "plus-infinity") return Infinity;
  if (state === "minus-infinity") return -Infinity;
  if (state === "minus-zero") return -0;
  return __tsp_sum_precise_from_bigint(accumulator.value);
}
