// ----- Scalar and Error namespaces -----

function __tsp_parse_int(text, radix, label = "Int.parse") {
  if (typeof text !== "string") throw new Error(`${label} expects a String`);
  let source = text.trim();
  if (source.length === 0) throw new Error(`${label}: empty string`);
  let negative = false;
  if (source[0] === "+" || source[0] === "-") {
    negative = source[0] === "-";
    source = source.slice(1);
  }
  if (source.length === 0) throw new Error(`${label}: missing digits`);
  const base = BigInt(radix);
  let value = 0n;
  for (const character of source) {
    const digit = parseInt(character, 36);
    if (Number.isNaN(digit) || digit >= radix) {
      throw new Error(`${label}: invalid digit "${character}"`);
    }
    value = value * base + BigInt(digit);
    if (value > __TSP_I64_MAX + 1n) throw new Error(`${label}: value out of range`);
  }
  if (negative) value = -value;
  if (value < __TSP_I64_MIN || value > __TSP_I64_MAX) {
    throw new Error(`${label}: value out of range`);
  }
  return value;
}

function __tsp_parse_int_bounded(text, radix, label, minimum, maximum) {
  const base = __tsp_int_count(radix, "radix");
  if (base < 2 || base > 36) __tsp_trap(`radix ${base} is out of range 2..36`);
  const value = __tsp_parse_int(text, base, label);
  if (value < minimum || value > maximum) {
    throw new Error(`${label}: value out of range`);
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
    return __tsp_parse_int(text, base);
  },
  Int8: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.Int8.parse", -128n, 127n);
    },
  },
  Int16: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.Int16.parse", -32768n, 32767n);
    },
  },
  Int32: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(
        text,
        radix,
        "Int.Int32.parse",
        -2147483648n,
        2147483647n,
      );
    },
  },
  UInt8: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.UInt8.parse", 0n, 255n);
    },
  },
  UInt16: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.UInt16.parse", 0n, 65535n);
    },
  },
  UInt32: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.UInt32.parse", 0n, 4294967295n);
    },
  },
  UInt64: {
    parse(text, radix = 10n) {
      return __tsp_parse_int_bounded(text, radix, "Int.UInt64.parse", 0n, __TSP_I64_MAX);
    },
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
    return __tsp_parse_float(text, "Float.parse");
  },
  Float32: {
    parse(text) {
      return __tsp_parse_float(text, "Float.Float32.parse");
    },
  },
};

function __tsp_parse_float(text, label = "Float.parse") {
  if (typeof text !== "string") throw new Error(`${label} expects a String`);
  const trimmed = text.trim();
  if (trimmed.length === 0) throw new Error(`${label}: empty string`);
  if (!/^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$/.test(trimmed)) {
    throw new Error(`${label}: invalid float "${text}"`);
  }
  return Number(trimmed);
}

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
