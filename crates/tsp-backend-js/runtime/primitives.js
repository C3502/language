// ----- Checked 64-bit integers -----

function __tsp_i64(value) {
  let result;
  if (typeof value === "bigint") {
    result = value;
  } else if (typeof value === "number") {
    if (!Number.isInteger(value)) __tsp_trap(`integer overflow: ${value} is not an integer`);
    result = BigInt(value);
  } else if (typeof value === "string") {
    try {
      result = BigInt(value);
    } catch (error) {
      __tsp_trap(`invalid Int value: ${value}`);
    }
  } else {
    __tsp_trap(`expected Int, got ${typeof value}`);
  }
  if (result < __TSP_I64_MIN || result > __TSP_I64_MAX) {
    __tsp_trap(`integer overflow: ${result} is outside Int range`);
  }
  return result;
}

function __tsp_iadd(left, right) {
  return __tsp_i64(__tsp_i64(left) + __tsp_i64(right));
}

function __tsp_isub(left, right) {
  return __tsp_i64(__tsp_i64(left) - __tsp_i64(right));
}

function __tsp_imul(left, right) {
  return __tsp_i64(__tsp_i64(left) * __tsp_i64(right));
}

function __tsp_idiv(left, right) {
  const a = __tsp_i64(left);
  const b = __tsp_i64(right);
  if (b === 0n) __tsp_trap("division by zero");
  if (a === __TSP_I64_MIN && b === -1n) __tsp_trap("integer overflow: Int.getMinValue() / -1");
  return __tsp_i64(a / b);
}

function __tsp_irem(left, right) {
  const a = __tsp_i64(left);
  const b = __tsp_i64(right);
  if (b === 0n) __tsp_trap("division by zero");
  return __tsp_i64(a % b);
}

function __tsp_ipow(base, exponent) {
  let a = __tsp_i64(base);
  let power = __tsp_i64(exponent);
  if (power < 0n) __tsp_trap("integer overflow: negative exponent");
  let result = 1n;
  while (power > 0n) {
    if (power & 1n) result = __tsp_imul(result, a);
    power >>= 1n;
    if (power > 0n) a = __tsp_imul(a, a);
  }
  return result;
}

function __tsp_ineg(value) {
  return __tsp_i64(-__tsp_i64(value));
}

function __tsp_ibitand(left, right) {
  return __tsp_i64(__tsp_i64(left) & __tsp_i64(right));
}

function __tsp_ibitor(left, right) {
  return __tsp_i64(__tsp_i64(left) | __tsp_i64(right));
}

function __tsp_ibitxor(left, right) {
  return __tsp_i64(__tsp_i64(left) ^ __tsp_i64(right));
}

function __tsp_ibitnot(value) {
  return __tsp_i64(~__tsp_i64(value));
}

function __tsp_ishl(left, right) {
  const shift = __tsp_shift_count(right);
  return BigInt.asIntN(64, __tsp_i64(left) << BigInt(shift));
}

function __tsp_ishr(left, right) {
  const shift = __tsp_shift_count(right);
  return BigInt.asIntN(64, __tsp_i64(left) >> BigInt(shift));
}

function __tsp_iushr(left, right) {
  const shift = __tsp_shift_count(right);
  return BigInt.asIntN(64, BigInt.asUintN(64, __tsp_i64(left)) >> BigInt(shift));
}

function __tsp_shift_count(value) {
  const count = __tsp_i64(value);
  if (count < 0n || count >= 64n) __tsp_trap("shift count out of range");
  return Number(count);
}

// ----- Equality and ordering protocols -----

function __tsp_eq(left, right) {
  if (left === null || left === undefined) return left === right;
  if (left && left.__tsp_enum === true) {
    if (!right || right.__tsp_enum !== true) return false;
    if (
      left.enumId !== right.enumId ||
      left.tag !== right.tag ||
      left.payload.length !== right.payload.length
    ) {
      return false;
    }
    for (let index = 0; index < left.payload.length; index++) {
      if (!__tsp_eq(left.payload[index], right.payload[index])) return false;
    }
    return true;
  }
  if ((typeof left === "object" || typeof left === "function") && typeof left.equals === "function") {
    return Boolean(left.equals(right));
  }
  return left === right;
}

function __tsp_same_value_zero(left, right) {
  if (typeof left === "number" && typeof right === "number") {
    if (Number.isNaN(left) && Number.isNaN(right)) return true;
  }
  return left === right;
}

