// ----- Hashable keys and insertion-ordered Map/Set -----

const __tsp_float_hash_buffer = new ArrayBuffer(8);
const __tsp_float_hash_view = new DataView(__tsp_float_hash_buffer);
const __tsp_identity_hashes = new WeakMap();
let __tsp_next_identity_hash = 1n;

function __tsp_mix64(value) {
  let hash = BigInt.asUintN(64, value);
  hash = BigInt.asUintN(64, hash + 0x9e3779b97f4a7c15n);
  hash = BigInt.asUintN(64, (hash ^ (hash >> 30n)) * 0xbf58476d1ce4e5b9n);
  hash = BigInt.asUintN(64, (hash ^ (hash >> 27n)) * 0x94d049bb133111ebn);
  return BigInt.asUintN(64, hash ^ (hash >> 31n));
}

function __tsp_float_hash_bits(value) {
  if (Number.isNaN(value)) return 0x7ff8000000000000n;
  if (value === 0) return 0n;
  __tsp_float_hash_view.setFloat64(0, value, false);
  return __tsp_float_hash_view.getBigUint64(0, false);
}

function __tsp_float_hash_code(value) {
  const bits = __tsp_float_hash_bits(value);
  return BigInt.asIntN(64, bits ^ (bits >> 32n));
}

function __tsp_string_hash_bytes(value) {
  let hash = 0xcbf29ce484222325n;
  for (let index = 0; index < value.length; ) {
    const codepoint = value.codePointAt(index);
    index += codepoint > 0xffff ? 2 : 1;
    let bytes;
    if (codepoint < 0x80) {
      bytes = [codepoint];
    } else if (codepoint < 0x800) {
      bytes = [0xc0 | (codepoint >> 6), 0x80 | (codepoint & 0x3f)];
    } else if (codepoint < 0x10000) {
      bytes = [
        0xe0 | (codepoint >> 12),
        0x80 | ((codepoint >> 6) & 0x3f),
        0x80 | (codepoint & 0x3f),
      ];
    } else {
      bytes = [
        0xf0 | (codepoint >> 18),
        0x80 | ((codepoint >> 12) & 0x3f),
        0x80 | ((codepoint >> 6) & 0x3f),
        0x80 | (codepoint & 0x3f),
      ];
    }
    for (const byte of bytes) {
      hash ^= BigInt(byte);
      hash = BigInt.asUintN(64, hash * 0x100000001b3n);
    }
  }
  return hash;
}

function __tsp_key_is_hashable(value) {
  return (
    value !== null &&
    (typeof value === "object" || typeof value === "function") &&
    typeof value.hashCode === "function" &&
    typeof value.equals === "function"
  );
}

function __tsp_key_normalize(value) {
  if (typeof value === "number" && value === 0) return 0;
  return value;
}

function __tsp_identity_hash(value) {
  let hash = __tsp_identity_hashes.get(value);
  if (hash === undefined) {
    hash = __tsp_next_identity_hash;
    __tsp_next_identity_hash += 1n;
    __tsp_identity_hashes.set(value, hash);
  }
  return hash;
}

function __tsp_key_hash(value) {
  if (value === undefined) return __tsp_mix64(0x1111111111111111n);
  if (value === null) return __tsp_mix64(0x2222222222222222n);
  if (typeof value === "boolean") {
    return __tsp_mix64(0x300n + (value ? 1n : 0n));
  }
  if (typeof value === "bigint") return __tsp_mix64(value);
  if (typeof value === "number") return __tsp_mix64(__tsp_float_hash_code(value));
  if (typeof value === "string") {
    return __tsp_mix64(__tsp_string_hash_bytes(value));
  }
  if (typeof value === "object" || typeof value === "function") {
    if (__tsp_key_is_hashable(value)) {
      const code = __tsp_call_method(value, "hashCode", []);
      if (typeof code !== "bigint") __tsp_trap("hashCode must return an Int");
      return __tsp_mix64(__tsp_i64(code));
    }
    return __tsp_mix64(__tsp_identity_hash(value));
  }
  return __tsp_mix64(__tsp_i64(0n));
}

function __tsp_keys_equal(left, right) {
  if (left === right) return true;
  if (typeof left === "number" && typeof right === "number") {
    return Number.isNaN(left) && Number.isNaN(right);
  }
  if (left === null || right === null || left === undefined || right === undefined) {
    return false;
  }
  if (__tsp_key_is_hashable(left) && __tsp_key_is_hashable(right)) {
    return Boolean(__tsp_call_method(left, "equals", [right]));
  }
  return false;
}

function __tsp_hash_slot(hash, mask) {
  return Number(BigInt.asUintN(32, hash)) & mask;
}

function __tsp_next_pow2(minimum) {
  let capacity = 8;
  while (capacity < minimum) capacity *= 2;
  return capacity;
}

