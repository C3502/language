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


Object.assign(__tsp_std, __tsp_math);
__tsp_std.Math = __tsp_math;
