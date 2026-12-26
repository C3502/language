// ----- Scalar and Error namespaces -----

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

function __tsp_error_constructor(message, cause) {
  const error = new globalThis.Error(message === undefined ? "" : __tsp_str(message));
  error.name = "Error";
  if (cause !== undefined) error.cause = cause;
  return error;
}
__tsp_error_constructor.prototype = globalThis.Error.prototype;

const __tsp_string_namespace = {
  fromCharCode(...codes) {
    return String.fromCharCode(...codes.map((code) => __tsp_int_count(code, "code unit")));
  },
  fromCodePoint(...points) {
    const converted = points.map((point) => __tsp_int_count(point, "code point"));
    for (const point of converted) {
      if (point < 0 || point > 0x10ffff) __tsp_trap(`invalid code point: ${point}`);
    }
    return String.fromCodePoint(...converted);
  },
  raw(template, ...substitutions) {
    return String.raw({ raw: __tsp_to_array(template) }, ...substitutions.map(__tsp_str));
  },
};

Object.assign(__tsp_std, {
  Int: __tsp_int_namespace,
  Float: __tsp_float_namespace,
  String: __tsp_string_namespace,
  Boolean: Object.freeze({}),
  Object: Object.freeze({}),
  Error: __tsp_error_constructor,
});
