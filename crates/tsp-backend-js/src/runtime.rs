//! Embedded JavaScript runtime helpers emitted at the top of every program.
//!
//! The runtime owns checked 64-bit integer arithmetic, trap propagation,
//! operator protocols, stable method binding, runtime type checks, enum
//! values, and a compact standard-library surface (`__tsp_std`).

/// Self-contained ESM runtime code emitted before user declarations.
pub(crate) const RUNTIME_JS: &str = r###"// ===== TSP runtime =====
const __TSP_I64_MIN = -9223372036854775808n;
const __TSP_I64_MAX = 9223372036854775807n;
const __TSP_ITERATOR_RESULT_ENUM = 4294967295;
const __TSP_JSON_VALUE_ENUM = 4294967294;
const __TSP_ORDERING_ENUM = 4294967293;
const __TSP_MONTH_ENUM = 4294967292;
const __TSP_WEEKDAY_ENUM = 4294967291;
const __TSP_BASE64_ALPHABET_ENUM = 4294967290;
const __TSP_TEXT_ENCODING_ENUM = 4294967289;

class __TspTrap extends Error {
  constructor(message) {
    super(String(message));
    this.name = "Trap";
    this.__tsp_trap = true;
  }
}

function __tsp_trap(message) {
  throw new __TspTrap(message);
}

// ----- Value formatting -----

function __tsp_enum_registry_lookup(id) {
  return __tsp_enum_registry.get(id);
}

function __tsp_str(value) {
  if (typeof value === "bigint") return value.toString();
  if (typeof value === "string") return value;
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") {
    if (Number.isNaN(value)) return "NaN";
    if (value === Infinity) return "Infinity";
    if (value === -Infinity) return "-Infinity";
    return String(value);
  }
  if (value && value.__tsp_enum === true) {
    const meta = __tsp_enum_registry_lookup(value.enumId);
    const variant =
      meta && meta.variants[value.tag] !== undefined
        ? `${meta.name}.${meta.variants[value.tag]}`
        : `Enum#${value.enumId}.${value.tag}`;
    if (value.payload.length === 0) return variant;
    return `${variant}(${value.payload.map(__tsp_str).join(", ")})`;
  }
  if (Array.isArray(value)) {
    return `[${value.map(__tsp_str).join(", ")}]`;
  }
  if (value instanceof Error) {
    return `${value.name ?? "Error"}: ${value.message ?? ""}`;
  }
  if (typeof value === "function") {
    return `[Function ${value.name || "anonymous"}]`;
  }
  if (value instanceof __TspMap || value instanceof Map) {
    const entries = [...value.entries()].map(([key, item]) => `${__tsp_str(key)} => ${__tsp_str(item)}`);
    return `Map(${entries.join(", ")})`;
  }
  if (value instanceof __TspSet || value instanceof Set) {
    return `Set(${[...value].map(__tsp_str).join(", ")})`;
  }
  if (typeof value.toString === "function" && value.toString !== Object.prototype.toString) {
    try {
      return String(value);
    } catch (error) {
      // Fall through to the generic object representation.
    }
  }
  return String(value);
}

function __tsp_concat(left, right) {
  return __tsp_str(left) + __tsp_str(right);
}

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

class __TspMap {
  constructor(iterable) {
    this._entries = [];
    this._index = [];
    this._used = 0;
    this._size = 0;
    if (iterable !== undefined && iterable !== null) {
      __tsp_iterate(iterable, (entry) => {
        const pair = Array.isArray(entry) ? entry : __tsp_to_array(entry);
        this.set(pair[0], pair[1]);
      });
    }
  }

  get size() {
    return this._size;
  }

  _findIndex(key, hash) {
    if (this._index.length === 0) return -1;
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    for (;;) {
      const value = this._index[slot];
      if (value === 0) return -1;
      if (value > 0) {
        const entry = this._entries[value - 1];
        if (entry && entry.alive && entry.hash === hash && __tsp_keys_equal(entry.key, key)) {
          return value - 1;
        }
      }
      slot = (slot + 1) & mask;
    }
  }

  _rebuildIndex(capacity) {
    capacity = Math.max(8, capacity);
    this._index = new Array(capacity).fill(0);
    this._used = 0;
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (entry.alive) this._indexInsert(index, entry.hash);
    }
  }

  _prepareIndex() {
    const desired = __tsp_next_pow2((this._size + 1) * 2);
    if (this._index.length < desired || this._used + 1 > this._index.length / 2) {
      this._rebuildIndex(Math.max(desired, this._index.length));
    }
  }

  _indexInsert(entryIndex, hash) {
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    let firstTombstone = -1;
    for (;;) {
      const value = this._index[slot];
      if (value === 0) {
        const target = firstTombstone >= 0 ? firstTombstone : slot;
        this._index[target] = entryIndex + 1;
        if (firstTombstone < 0) this._used += 1;
        return;
      }
      if (value === -1 && firstTombstone < 0) firstTombstone = slot;
      slot = (slot + 1) & mask;
    }
  }

  _indexRemove(entryIndex, hash) {
    if (this._index.length === 0) return;
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    for (;;) {
      const value = this._index[slot];
      if (value === 0) return;
      if (value === entryIndex + 1) {
        this._index[slot] = -1;
        return;
      }
      slot = (slot + 1) & mask;
    }
  }

  _appendRaw(key, value, hash) {
    const entryIndex = this._entries.length;
    this._entries.push({ key, value, hash, alive: true });
    this._size += 1;
    this._indexInsert(entryIndex, hash);
  }

  _setNormalized(key, hash, value) {
    const index = this._findIndex(key, hash);
    if (index >= 0) {
      this._entries[index].value = value;
      return;
    }
    this._prepareIndex();
    this._appendRaw(key, value, hash);
  }

  set(key, value) {
    const normalized = __tsp_key_normalize(key);
    const hash = __tsp_key_hash(normalized);
    this._setNormalized(normalized, hash, value);
    return this;
  }

  get(key) {
    const normalized = __tsp_key_normalize(key);
    const index = this._findIndex(normalized, __tsp_key_hash(normalized));
    return index >= 0 ? this._entries[index].value : undefined;
  }

  has(key) {
    const normalized = __tsp_key_normalize(key);
    return this._findIndex(normalized, __tsp_key_hash(normalized)) >= 0;
  }

  delete(key) {
    const normalized = __tsp_key_normalize(key);
    const hash = __tsp_key_hash(normalized);
    const index = this._findIndex(normalized, hash);
    if (index < 0) return false;
    const entry = this._entries[index];
    entry.alive = false;
    entry.key = undefined;
    entry.value = undefined;
    entry.hash = 0n;
    this._size -= 1;
    this._indexRemove(index, hash);
    return true;
  }

  clear() {
    this._entries = [];
    this._index = [];
    this._used = 0;
    this._size = 0;
  }

  forEach(callback) {
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (entry.alive) callback(entry.value, entry.key, this);
    }
  }

  *keys() {
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (entry.alive) yield entry.key;
    }
  }

  *values() {
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (entry.alive) yield entry.value;
    }
  }

  *entries() {
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (entry.alive) yield [entry.key, entry.value];
    }
  }

  iterator() {
    return this.entries();
  }

  clone() {
    const copy = new __TspMap();
    for (let index = 0; index < this._entries.length; index += 1) {
      const entry = this._entries[index];
      if (!entry.alive) continue;
      copy._prepareIndex();
      copy._appendRaw(entry.key, entry.value, entry.hash);
    }
    return copy;
  }

  getOrInsert(key, value) {
    const normalized = __tsp_key_normalize(key);
    const hash = __tsp_key_hash(normalized);
    const index = this._findIndex(normalized, hash);
    if (index >= 0) return this._entries[index].value;
    this._setNormalized(normalized, hash, value);
    return value;
  }

  getOrInsertComputed(key, callback) {
    const normalized = __tsp_key_normalize(key);
    const hash = __tsp_key_hash(normalized);
    const index = this._findIndex(normalized, hash);
    if (index >= 0) return this._entries[index].value;
    const value = callback(normalized);
    this._setNormalized(normalized, hash, value);
    return value;
  }
}

function __tsp_setlike_size(other) {
  const size = __tsp_member_get(other, "size");
  if (typeof size !== "bigint" || size < 0n) {
    __tsp_trap("set-like size must be a non-negative Int");
  }
  return size;
}

function __tsp_setlike_has(other, value) {
  return Boolean(__tsp_call_method(other, "has", [value]));
}

function __tsp_setlike_keys_array(other) {
  return __tsp_to_array(__tsp_call_method(other, "keys", []));
}

class __TspSet {
  constructor(iterable) {
    this._items = [];
    this._index = [];
    this._used = 0;
    this._size = 0;
    if (iterable !== undefined && iterable !== null) {
      __tsp_iterate(iterable, (value) => this.add(value));
    }
  }

  get size() {
    return this._size;
  }

  _findIndex(value, hash) {
    if (this._index.length === 0) return -1;
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    for (;;) {
      const indexed = this._index[slot];
      if (indexed === 0) return -1;
      if (indexed > 0) {
        const entry = this._items[indexed - 1];
        if (entry && entry.alive && entry.hash === hash && __tsp_keys_equal(entry.value, value)) {
          return indexed - 1;
        }
      }
      slot = (slot + 1) & mask;
    }
  }

  _rebuildIndex(capacity) {
    capacity = Math.max(8, capacity);
    this._index = new Array(capacity).fill(0);
    this._used = 0;
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive) this._indexInsert(index, entry.hash);
    }
  }

  _prepareIndex() {
    const desired = __tsp_next_pow2((this._size + 1) * 2);
    if (this._index.length < desired || this._used + 1 > this._index.length / 2) {
      this._rebuildIndex(Math.max(desired, this._index.length));
    }
  }

  _indexInsert(entryIndex, hash) {
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    let firstTombstone = -1;
    for (;;) {
      const indexed = this._index[slot];
      if (indexed === 0) {
        const target = firstTombstone >= 0 ? firstTombstone : slot;
        this._index[target] = entryIndex + 1;
        if (firstTombstone < 0) this._used += 1;
        return;
      }
      if (indexed === -1 && firstTombstone < 0) firstTombstone = slot;
      slot = (slot + 1) & mask;
    }
  }

  _indexRemove(entryIndex, hash) {
    if (this._index.length === 0) return;
    const mask = this._index.length - 1;
    let slot = __tsp_hash_slot(hash, mask);
    for (;;) {
      const indexed = this._index[slot];
      if (indexed === 0) return;
      if (indexed === entryIndex + 1) {
        this._index[slot] = -1;
        return;
      }
      slot = (slot + 1) & mask;
    }
  }

  _appendRaw(value, hash) {
    const entryIndex = this._items.length;
    this._items.push({ value, hash, alive: true });
    this._size += 1;
    this._indexInsert(entryIndex, hash);
  }

  add(value) {
    const normalized = __tsp_key_normalize(value);
    const hash = __tsp_key_hash(normalized);
    if (this._findIndex(normalized, hash) >= 0) return this;
    this._prepareIndex();
    this._appendRaw(normalized, hash);
    return this;
  }

  has(value) {
    const normalized = __tsp_key_normalize(value);
    return this._findIndex(normalized, __tsp_key_hash(normalized)) >= 0;
  }

  delete(value) {
    const normalized = __tsp_key_normalize(value);
    const hash = __tsp_key_hash(normalized);
    const index = this._findIndex(normalized, hash);
    if (index < 0) return false;
    const entry = this._items[index];
    entry.alive = false;
    entry.value = undefined;
    entry.hash = 0n;
    this._size -= 1;
    this._indexRemove(index, hash);
    return true;
  }

  clear() {
    this._items = [];
    this._index = [];
    this._used = 0;
    this._size = 0;
  }

  forEach(callback) {
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive) callback(entry.value, entry.value, this);
    }
  }

  *keys() {
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive) yield entry.value;
    }
  }

  *values() {
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive) yield entry.value;
    }
  }

  *entries() {
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive) yield [entry.value, entry.value];
    }
  }

  iterator() {
    return this.values();
  }

  clone() {
    const copy = new __TspSet();
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (!entry.alive) continue;
      copy._prepareIndex();
      copy._appendRaw(entry.value, entry.hash);
    }
    return copy;
  }

  difference(other) {
    const result = new __TspSet();
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive && !__tsp_setlike_has(other, entry.value)) {
        result.add(entry.value);
      }
    }
    return result;
  }

  intersection(other) {
    const result = new __TspSet();
    const otherSize = __tsp_setlike_size(other);
    if (BigInt(this._size) <= otherSize) {
      for (let index = 0; index < this._items.length; index += 1) {
        const entry = this._items[index];
        if (entry.alive && __tsp_setlike_has(other, entry.value)) {
          result.add(entry.value);
        }
      }
    } else {
      for (const key of __tsp_setlike_keys_array(other)) {
        if (this.has(key)) result.add(key);
      }
    }
    return result;
  }

  isDisjointFrom(other) {
    const otherSize = __tsp_setlike_size(other);
    if (BigInt(this._size) <= otherSize) {
      for (let index = 0; index < this._items.length; index += 1) {
        const entry = this._items[index];
        if (entry.alive && __tsp_setlike_has(other, entry.value)) return false;
      }
    } else {
      for (const key of __tsp_setlike_keys_array(other)) {
        if (this.has(key)) return false;
      }
    }
    return true;
  }

  isSubsetOf(other) {
    const otherSize = __tsp_setlike_size(other);
    if (BigInt(this._size) > otherSize) return false;
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive && !__tsp_setlike_has(other, entry.value)) return false;
    }
    return true;
  }

  isSupersetOf(other) {
    const otherSize = __tsp_setlike_size(other);
    if (BigInt(this._size) < otherSize) return false;
    for (const key of __tsp_setlike_keys_array(other)) {
      if (!this.has(key)) return false;
    }
    return true;
  }

  symmetricDifference(other) {
    const result = new __TspSet();
    for (let index = 0; index < this._items.length; index += 1) {
      const entry = this._items[index];
      if (entry.alive && !__tsp_setlike_has(other, entry.value)) {
        result.add(entry.value);
      }
    }
    for (const key of __tsp_setlike_keys_array(other)) {
      if (!this.has(key)) result.add(key);
    }
    return result;
  }

  union(other) {
    const result = this.clone();
    for (const key of __tsp_setlike_keys_array(other)) {
      result.add(key);
    }
    return result;
  }
}

function __tsp_ordering_value(order) {
  if (order !== null && order !== undefined && order.__tsp_enum === true) {
    return Number(order.tag);
  }
  if (typeof order === "bigint") return Number(order);
  if (typeof order === "number") return order;
  return 3;
}

function __tsp_ordering_to_comparison(order) {
  const value = __tsp_ordering_value(order);
  if (value === 0) return -1;
  if (value === 1) return 0;
  if (value === 2) return 1;
  return NaN;
}

function __tsp_cmp(left, right) {
  if (
    left !== null &&
    left !== undefined &&
    (typeof left === "object" || typeof left === "function") &&
    typeof left.compareTo === "function"
  ) {
    return __tsp_ordering_to_comparison(left.compareTo(right));
  }
  if (typeof left === "number" || typeof right === "number") {
    const a = Number(left);
    const b = Number(right);
    if (Number.isNaN(a) || Number.isNaN(b)) return NaN;
    if (a < b) return -1;
    if (a > b) return 1;
    return 0;
  }
  if (left === right) return 0;
  if (left < right) return -1;
  if (left > right) return 1;
  return 0;
}

// ----- Enums and runtime types -----

const __tsp_enum_registry = new Map();
const __tsp_class_registry = new Map();

function __tsp_register_enum(id, name, tagged, variants) {
  __tsp_enum_registry.set(id, { name, tagged, variants });
}

function __tsp_register_class(id, constructor, name) {
  __tsp_class_registry.set(id, constructor);
}

function __tsp_enum(enumId, tag, ...payload) {
  return Object.freeze({
    __tsp_enum: true,
    enumId,
    tag,
    payload: Object.freeze(payload),
  });
}

function __tsp_enum_tag(value) {
  if (!value || value.__tsp_enum !== true) __tsp_trap("expected an enum value");
  return BigInt(value.tag);
}

function __tsp_enum_field(value, index) {
  if (!value || value.__tsp_enum !== true) __tsp_trap("expected an enum value");
  if (index < 0 || index >= value.payload.length) return undefined;
  return value.payload[index];
}

function __tsp_desc_name(desc) {
  if (desc.name) return desc.name;
  if (desc.kind === "union") return desc.items.map(__tsp_desc_name).join(" | ");
  if (desc.kind === "intersection") return desc.items.map(__tsp_desc_name).join(" & ");
  return desc.kind;
}

function __tsp_is(value, desc) {
  switch (desc.kind) {
    case "int":
      return typeof value === "bigint";
    case "float":
      return typeof value === "number";
    case "string":
      return typeof value === "string";
    case "bool":
      return typeof value === "boolean";
    case "null":
      return value === null;
    case "undefined":
      return value === undefined;
    case "unknown":
      return true;
    case "union":
      return desc.items.some((item) => __tsp_is(value, item));
    case "intersection":
      return desc.items.every((item) => __tsp_is(value, item));
    case "class": {
      const constructor = __tsp_class_registry.get(desc.id);
      if (constructor) return value instanceof constructor;
      return value !== null && typeof value === "object" && value.constructor && value.constructor.name === desc.name;
    }
    case "enum": {
      if (value !== null && value !== undefined && value.__tsp_enum === true) {
        return value.enumId === desc.id;
      }
      const meta = __tsp_enum_registry_lookup(desc.id);
      if (!meta) return typeof value === "bigint";
      return !meta.tagged && typeof value === "bigint";
    }
    case "interface": {
      if (value === null || value === undefined) return false;
      let current = value;
      while (current !== null && current !== undefined) {
        if (current.__tsp_interfaces && current.__tsp_interfaces.has(desc.id)) return true;
        current = Object.getPrototypeOf(current);
      }
      return false;
    }
    default:
      return false;
  }
}

function __tsp_cast(value, desc) {
  if (!__tsp_is(value, desc)) {
    __tsp_trap(`type cast failed: expected ${__tsp_desc_name(desc)}`);
  }
  return value;
}

// ----- Member access, method binding, and indexing -----

const __tsp_member_cache = new WeakMap();
const __tsp_field_state = new WeakMap();

function __tsp_cache_table(object) {
  let table = __tsp_member_cache.get(object);
  if (!table) {
    table = new Map();
    __tsp_member_cache.set(object, table);
  }
  return table;
}

function __tsp_bind(object, key) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot read method "${String(key)}" of ${object}`);
  }
  if (typeof object !== "object" && typeof object !== "function") {
    const method = object[key];
    if (typeof method !== "function") __tsp_trap(`member "${String(key)}" is not a method`);
    return method.bind(object);
  }
  const table = __tsp_cache_table(object);
  if (!table.has(key)) {
    const method = object[key];
    if (typeof method !== "function") __tsp_trap(`member "${String(key)}" is not a method`);
    table.set(key, method.bind(object));
  }
  return table.get(key);
}

function __tsp_cache_computed(object, key, factory) {
  const table = __tsp_cache_table(object);
  if (!table.has(key)) table.set(key, factory());
  return table.get(key);
}

function __tsp_member_set(object, key, value) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot set member "${String(key)}" of ${object}`);
  }
  if (object instanceof RegExp && key === "lastIndex") {
    object.lastIndex = __tsp_int_count(value, "lastIndex");
    return value;
  }
  if (typeof object === "object" || typeof object === "function") {
    const hasOwn = Object.prototype.hasOwnProperty.call(object, key);
    if (!hasOwn) {
      const setter = object["set_" + String(key)];
      if (typeof setter === "function") {
        setter.call(object, value);
        const table = __tsp_member_cache.get(object);
        if (table) table.delete(key);
        return value;
      }
    }
  }
  object[key] = value;
  if (typeof object === "object" || typeof object === "function") {
    const table = __tsp_member_cache.get(object);
    if (table) table.delete(key);
  }
  return value;
}

function __tsp_int_count(value, label) {
  if (typeof value === "bigint") {
    const number = Number(value);
    if (!Number.isSafeInteger(number)) __tsp_trap(`${label} is out of range`);
    return number;
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) return value;
    return Math.trunc(value);
  }
  if (typeof value === "boolean") return value ? 1 : 0;
  if (typeof value === "string") {
    const parsed = Number(value);
    if (!Number.isNaN(parsed)) return parsed;
  }
  __tsp_trap(`${label} must be an Int`);
}

function __tsp_optional_int(value, label) {
  return value === undefined ? undefined : __tsp_int_count(value, label);
}

function __tsp_index_get(object, index) {
  if (object === null || object === undefined) __tsp_trap("cannot index null or undefined");
  if (Array.isArray(object) || typeof object === "string") {
    const position = __tsp_int_count(index, "index");
    if (position < 0 || position >= object.length) {
      __tsp_trap(`index out of bounds: ${position} (length ${object.length})`);
    }
    return object[position];
  }
  if (typeof object.get === "function") return object.get(index);
  __tsp_trap("value is not indexable");
}

function __tsp_index_get_optional(object, index) {
  if (object === null || object === undefined) return undefined;
  return __tsp_index_get(object, index);
}

function __tsp_index_set(object, index, value) {
  if (object === null || object === undefined) __tsp_trap("cannot index null or undefined");
  if (Array.isArray(object)) {
    const position = __tsp_int_count(index, "index");
    if (position < 0 || position >= object.length) {
      __tsp_trap(`index out of bounds: ${position} (length ${object.length})`);
    }
    object[position] = value;
    return value;
  }
  if (typeof object.set === "function") {
    object.set(index, value);
    return value;
  }
  __tsp_trap("value is not indexable");
}

// ----- Iterator protocol -----

function __tsp_iterator_result(yielded, value) {
  return __tsp_enum(__TSP_ITERATOR_RESULT_ENUM, yielded ? 0 : 1, value);
}

function __tsp_wrap_iterator(iterator, mapValue) {
  let finished = false;
  return {
    next() {
      if (finished) return __tsp_iterator_result(false, undefined);
      const step = iterator.next();
      if (step.done) {
        finished = true;
        return __tsp_iterator_result(false, undefined);
      }
      const value = mapValue ? mapValue(step.value) : step.value;
      return __tsp_iterator_result(true, value);
    },
    iterator() {
      return this;
    },
  };
}

function __tsp_wrap_generator(genFn) {
  let state = 0; // Created, Running, Suspended, Completed, Disposed
  let generator = null;

  function settled(step) {
    if (step.done) {
      state = 3;
      return __tsp_iterator_result(false, step.value);
    }
    state = 2;
    return __tsp_iterator_result(true, step.value);
  }

  function failed(error) {
    state = 3;
    throw error;
  }

  function isPromiseLike(value) {
    return value !== null && typeof value === "object" && typeof value.then === "function";
  }

  return {
    next() {
      if (state === 1) __tsp_trap("generator is already running");
      if (state === 4) return __tsp_iterator_result(false, undefined);
      if (state === 3) return __tsp_iterator_result(false, undefined);
      if (generator === null) generator = genFn();
      state = 1;
      let step;
      try {
        step = generator.next();
      } catch (error) {
        failed(error);
      }
      if (isPromiseLike(step)) {
        // Async generators return a promise for each step; adapt it to the
        // TSP IteratorResult enum once the step settles.
        return step.then(settled, failed);
      }
      return settled(step);
    },
    iterator() {
      return this;
    },
    dispose() {
      if (state === 1) __tsp_trap("cannot dispose a running generator");
      if (state === 0) {
        state = 4;
        return;
      }
      if (state === 2 && generator !== null) {
        state = 1;
        let result;
        try {
          result = generator.return();
        } catch (error) {
          state = 4;
          throw error;
        }
        if (isPromiseLike(result)) {
          return result.then(
            () => {
              state = 4;
            },
            (error) => {
              state = 4;
              throw error;
            },
          );
        }
        state = 4;
        return;
      }
      state = state === 3 ? 3 : 4;
    },
  };
}

function* __tsp_delegate(value) {
  if (value === null || value === undefined) __tsp_trap("cannot delegate null or undefined");
  if (Array.isArray(value) || typeof value === "string") {
    for (const item of value) yield item;
    return;
  }
  const iterator = typeof value.iterator === "function"
    ? __tsp_call_method(value, "iterator", [])
    : value;
  let completed = false;
  try {
    while (true) {
      const step = __tsp_iterator_step(iterator);
      if (step.done) {
        completed = true;
        return step.value;
      }
      yield step.value;
    }
  } finally {
    if (!completed && iterator && typeof iterator.dispose === "function") {
      iterator.dispose();
    }
  }
}

function __tsp_iterator_step(iterator) {
  const step = __tsp_call_method(iterator, "next", []);
  if (step && step.__tsp_enum === true) {
    return {
      done: Number(step.tag) !== 0,
      value: step.payload.length > 0 ? step.payload[0] : undefined,
    };
  }
  return { done: Boolean(step.done), value: step.value };
}

function __tsp_iterate(iterable, callback) {
  if (iterable === null || iterable === undefined) __tsp_trap("cannot iterate null or undefined");
  if (typeof iterable === "string" || Array.isArray(iterable)) {
    let index = 0;
    for (const value of iterable) {
      callback(value, index);
      index += 1;
    }
    return;
  }
  if (typeof iterable.iterator === "function") {
    const iterator = __tsp_call_method(iterable, "iterator", []);
    let index = 0;
    while (true) {
      const step = __tsp_iterator_step(iterator);
      if (step.done) break;
      callback(step.value, index);
      index += 1;
    }
    return;
  }
  if (typeof iterable[Symbol.iterator] === "function") {
    let index = 0;
    for (const value of iterable) {
      callback(value, index);
      index += 1;
    }
    return;
  }
  __tsp_trap("value is not iterable");
}

function __tsp_to_array(iterable) {
  if (Array.isArray(iterable)) return iterable.slice();
  const values = [];
  __tsp_iterate(iterable, (value) => values.push(value));
  return values;
}

// ----- Primitive members -----

function __tsp_bigint_ordering(left, right) {
  if (left < right) return 0n;
  if (left > right) return 1n;
  return 2n;
}

function __tsp_bigint_member(value, key) {
  if (key === "toString") {
    return (radix) => {
      if (radix === undefined) return value.toString();
      const base = __tsp_int_count(radix, "radix");
      if (base < 2 || base > 36) __tsp_trap(`radix ${base} is out of range 2..36`);
      return value.toString(base);
    };
  }
  if (key === "toFloat") return () => Number(value);
  if (key === "toInt8") return () => __tsp_conversion(value, -128n, 127n, "Int8");
  if (key === "toInt16") return () => __tsp_conversion(value, -32768n, 32767n, "Int16");
  if (key === "toInt32") return () => __tsp_conversion(value, -2147483648n, 2147483647n, "Int32");
  if (key === "toUInt8") return () => __tsp_conversion(value, 0n, 255n, "UInt8");
  if (key === "toUInt16") return () => __tsp_conversion(value, 0n, 65535n, "UInt16");
  if (key === "toUInt32") return () => __tsp_conversion(value, 0n, 4294967295n, "UInt32");
  if (key === "toUInt64") return () => __tsp_conversion(value, 0n, __TSP_I64_MAX, "UInt64");
  if (key === "equals") return (other) => value === other;
  if (key === "compareTo") return (other) => __tsp_bigint_ordering(value, other);
  if (key === "hashCode") return () => value;
  const member = value[key];
  return typeof member === "function" ? member.bind(value) : member;
}

function __tsp_conversion(value, minimum, maximum, name) {
  if (value < minimum || value > maximum) {
    __tsp_trap(`integer overflow: ${value} is outside ${name} range`);
  }
  return value;
}

function __tsp_number_member(value, key) {
  if (key === "toString") {
    return (radix) => {
      if (radix === undefined) return String(value);
      const base = __tsp_int_count(radix, "radix");
      if (base < 2 || base > 36) __tsp_trap(`radix ${base} is out of range 2..36`);
      return value.toString(base);
    };
  }
  if (key === "isFinite") return () => Number.isFinite(value);
  if (key === "isNaN") return () => Number.isNaN(value);
  if (key === "isInteger") return () => Number.isInteger(value);
  if (key === "toFixed") {
    return (digits) => {
      const count = __tsp_optional_int(digits, "digits");
      if (count !== undefined && (count < 0 || count > 100)) __tsp_trap("toFixed digits out of range");
      return value.toFixed(count);
    };
  }
  if (key === "toExponential") {
    return (digits) => {
      const count = __tsp_optional_int(digits, "digits");
      if (count !== undefined && (count < 0 || count > 100)) __tsp_trap("toExponential digits out of range");
      return value.toExponential(count);
    };
  }
  if (key === "toPrecision") {
    return (precision) => {
      const count = __tsp_optional_int(precision, "precision");
      if (count !== undefined && (count < 1 || count > 100)) __tsp_trap("toPrecision precision out of range");
      return value.toPrecision(count);
    };
  }
  if (key === "toInt") {
    return () => {
      if (!Number.isFinite(value)) __tsp_trap("cannot convert non-finite Float to Int");
      return __tsp_i64(BigInt(Math.trunc(value)));
    };
  }
  if (key === "equals") return (other) => value === other;
  if (key === "compareTo") {
    return (other) => {
      if (Number.isNaN(value) || Number.isNaN(other)) return 3n;
      if (value < other) return 0n;
      if (value > other) return 1n;
      return 2n;
    };
  }
  if (key === "hashCode") return () => __tsp_float_hash_code(value);
  const member = value[key];
  return typeof member === "function" ? member.bind(value) : member;
}

function __tsp_string_member(value, key) {
  if (key === "length") return BigInt(value.length);
  if (key === "iterator") return () => __tsp_wrap_iterator(value[Symbol.iterator](), null);
  if (key === "equals") return (other) => value === other;
  if (key === "hashCode") return () => BigInt.asIntN(64, __tsp_string_hash_bytes(value));
  if (key === "compareTo") {
    return (other) => {
      if (value < other) return 0n;
      if (value > other) return 1n;
      return 2n;
    };
  }
  if (key === "at") {
    return (index) => value.at(__tsp_optional_int(index, "index") ?? 0);
  }
  if (key === "charAt") {
    return (index) => value.charAt(__tsp_optional_int(index, "index") ?? 0);
  }
  if (key === "charCodeAt") {
    return (index) => {
      const position = __tsp_optional_int(index, "index") ?? 0;
      if (position < 0 || position >= value.length) return undefined;
      return BigInt(value.charCodeAt(position));
    };
  }
  if (key === "codePointAt") {
    return (index) => {
      const position = __tsp_optional_int(index, "index") ?? 0;
      if (position < 0 || position >= value.length) return undefined;
      return BigInt(value.codePointAt(position));
    };
  }
  if (key === "startsWith" || key === "endsWith" || key === "includes") {
    return (search, position) => value[key](search, __tsp_optional_int(position, "position"));
  }
  if (key === "indexOf" || key === "lastIndexOf") {
    return (search, position) => BigInt(value[key](search, __tsp_optional_int(position, "position")));
  }
  if (key === "slice" || key === "substring") {
    return (start, end) =>
      value[key](__tsp_optional_int(start, "start"), __tsp_optional_int(end, "end"));
  }
  if (key === "repeat") {
    return (count) => {
      const times = __tsp_int_count(count, "count");
      if (times < 0) __tsp_trap("repeat count must be non-negative");
      return value.repeat(times);
    };
  }
  if (key === "padStart" || key === "padEnd") {
    return (length, fill) => value[key](__tsp_int_count(length, "length"), fill);
  }
  if (key === "concat") return (...items) => value + items.map(__tsp_str).join("");
  if (key === "split") {
    return (separator, limit) => value.split(separator, __tsp_optional_int(limit, "limit"));
  }
  if (key === "match") {
    return (pattern) => {
      const result = value.match(pattern);
      return result === null ? undefined : result;
    };
  }
  if (key === "matchAll") {
    return (pattern) => __tsp_wrap_iterator(value.matchAll(pattern), null);
  }
  if (key === "search") return (pattern) => BigInt(value.search(pattern));
  if (key === "normalize") return (form) => value.normalize(form);
  if (key === "toString") return () => value;
  if (key === "replace" || key === "replaceAll") return (search, replacement) => value[key](search, replacement);
  const member = value[key];
  return typeof member === "function" ? member.bind(value) : member;
}

function __tsp_boolean_member(value, key) {
  if (key === "toString") return () => (value ? "true" : "false");
  if (key === "equals") return (other) => value === other;
  if (key === "hashCode") return () => (value ? 1n : 0n);
  const member = value[key];
  return typeof member === "function" ? member.bind(value) : member;
}

// ----- Array, Map, Set, and RegExp members -----

function __tsp_index_callback(callback) {
  return (value, index, array) => callback(value, BigInt(index), array);
}

function __tsp_reduce_callback(callback) {
  return (accumulator, value, index, array) => callback(accumulator, value, BigInt(index), array);
}

function __tsp_array_member(array, key) {
  if (key === "length") return BigInt(array.length);
  if (key === "get") return (index) => __tsp_index_get(array, index);
  if (key === "set") {
    return (index, value) => {
      __tsp_index_set(array, index, value);
      return value;
    };
  }
  if (key === "iterator" || key === "values") {
    return __tsp_cache_computed(array, "iterator", () => () => __tsp_wrap_iterator(array[Symbol.iterator](), null));
  }
  if (key === "keys") {
    return __tsp_cache_computed(array, "keys", () => () => __tsp_wrap_iterator(array.keys(), (value) => BigInt(value)));
  }
  if (key === "entries") {
    return __tsp_cache_computed(array, "entries", () => () =>
      __tsp_wrap_iterator(array.entries(), (pair) => [BigInt(pair[0]), pair[1]])
    );
  }
  if (key === "at") {
    return __tsp_cache_computed(array, "at", () => (index) => array.at(__tsp_int_count(index, "index")));
  }
  if (key === "push" || key === "unshift") {
    return __tsp_cache_computed(array, key, () => (...items) => BigInt(Array.prototype[key].apply(array, items)));
  }
  if (key === "slice") {
    return __tsp_cache_computed(array, "slice", () => (start, end) =>
      Array.prototype.slice.call(array, __tsp_optional_int(start, "start"), __tsp_optional_int(end, "end"))
    );
  }
  if (key === "splice") {
    return __tsp_cache_computed(array, "splice", () => (...args) => {
      const converted = args.map((item, index) => (index < 2 ? __tsp_optional_int(item, "index") : item));
      return Array.prototype.splice.apply(array, converted);
    });
  }
  if (key === "indexOf" || key === "lastIndexOf") {
    return __tsp_cache_computed(array, key, () => (value, fromIndex) =>
      BigInt(Array.prototype[key].call(array, value, __tsp_optional_int(fromIndex, "fromIndex")))
    );
  }
  if (key === "firstIndexOf") {
    return __tsp_cache_computed(array, "firstIndexOf", () => (value, fromIndex) => {
      let start = __tsp_optional_int(fromIndex, "fromIndex") ?? 0;
      if (start < 0) start += array.length;
      if (start < 0) start = 0;
      for (let index = start; index < array.length; index++) {
        if (__tsp_same_value_zero(array[index], value)) return BigInt(index);
      }
      return -1n;
    });
  }
  if (key === "includes") {
    return __tsp_cache_computed(array, "includes", () => (value, fromIndex) =>
      Array.prototype.includes.call(array, value, __tsp_optional_int(fromIndex, "fromIndex"))
    );
  }
  if (key === "fill") {
    return __tsp_cache_computed(array, "fill", () => (value, start, end) =>
      Array.prototype.fill.call(array, value, __tsp_optional_int(start, "start"), __tsp_optional_int(end, "end"))
    );
  }
  if (key === "copyWithin") {
    return __tsp_cache_computed(array, "copyWithin", () => (target, start, end) =>
      Array.prototype.copyWithin.call(
        array,
        __tsp_int_count(target, "target"),
        __tsp_int_count(start, "start"),
        __tsp_optional_int(end, "end")
      )
    );
  }
  if (key === "flat") {
    return __tsp_cache_computed(array, "flat", () => (depth) =>
      Array.prototype.flat.call(array, __tsp_optional_int(depth, "depth") ?? 1)
    );
  }
  if (key === "sort" || key === "toSorted") {
    return __tsp_cache_computed(array, key, () => (compare) => {
      const comparator =
        typeof compare === "function"
          ? (left, right) => {
              const result = __tsp_ordering_to_comparison(compare(left, right));
              return Number.isNaN(result) ? 0 : result;
            }
          : (left, right) => {
              const result = __tsp_cmp(left, right);
              return Number.isNaN(result) ? 0 : result;
            };
      if (key === "toSorted") return Array.prototype.toSorted.call(array, comparator);
      return Array.prototype.sort.call(array, comparator);
    });
  }
  if (key === "toReversed") {
    return __tsp_cache_computed(array, "toReversed", () => () => Array.prototype.toReversed.call(array));
  }
  if (key === "reduce" || key === "reduceRight") {
    return __tsp_cache_computed(array, key, () => (...args) => {
      const callback = __tsp_reduce_callback(args[0]);
      if (args.length >= 2) return Array.prototype[key].call(array, callback, args[1]);
      if (array.length === 0) __tsp_trap(`${key} of empty array with no initial value`);
      return Array.prototype[key].call(array, callback);
    });
  }
  if (key === "findIndex" || key === "findLastIndex") {
    return __tsp_cache_computed(array, key, () => (callback) => {
      const index = Array.prototype[key].call(array, __tsp_index_callback(callback));
      return index === -1 ? -1n : BigInt(index);
    });
  }
  if (key === "map" || key === "filter" || key === "forEach" || key === "find" || key === "findLast" || key === "some" || key === "every" || key === "flatMap") {
    return __tsp_cache_computed(array, key, () => (callback, thisArg) =>
      Array.prototype[key].call(array, __tsp_index_callback(callback), thisArg)
    );
  }
  return __tsp_bind(array, key);
}

function __tsp_map_member(map, key) {
  if (key === "size") return BigInt(map.size);
  if (key === "iterator" || key === "entries") {
    return __tsp_cache_computed(map, "entries", () => () => __tsp_wrap_iterator(map.entries(), (pair) => [pair[0], pair[1]]));
  }
  if (key === "keys") return __tsp_cache_computed(map, "keys", () => () => __tsp_wrap_iterator(map.keys(), null));
  if (key === "values") return __tsp_cache_computed(map, "values", () => () => __tsp_wrap_iterator(map.values(), null));
  return __tsp_bind(map, key);
}

function __tsp_set_member(set, key) {
  if (key === "size") return BigInt(set.size);
  if (key === "iterator" || key === "values" || key === "keys") {
    return __tsp_cache_computed(set, "values", () => () => __tsp_wrap_iterator(set.values(), null));
  }
  if (key === "entries") {
    return __tsp_cache_computed(set, "entries", () => () =>
      __tsp_wrap_iterator(set.entries(), (pair) => [pair[0], pair[1]])
    );
  }
  return __tsp_bind(set, key);
}

function __tsp_regexp_member(regexp, key) {
  if (key === "lastIndex") return BigInt(regexp.lastIndex);
  if (key === "exec") {
    return (text) => {
      const result = regexp.exec(text);
      return result === null ? undefined : result;
    };
  }
  return __tsp_bind(regexp, key);
}

function __tsp_member_get(object, key) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot read member "${String(key)}" of ${object}`);
  }
  if (typeof object === "string") return __tsp_string_member(object, key);
  if (typeof object === "number") return __tsp_number_member(object, key);
  if (typeof object === "bigint") return __tsp_bigint_member(object, key);
  if (typeof object === "boolean") return __tsp_boolean_member(object, key);
  if (Array.isArray(object)) return __tsp_array_member(object, key);
  if (object instanceof __TspMap || object instanceof Map) return __tsp_map_member(object, key);
  if (object instanceof __TspSet || object instanceof Set) return __tsp_set_member(object, key);
  if (object instanceof RegExp) return __tsp_regexp_member(object, key);
  if (typeof object === "object" || typeof object === "function") {
    const hasOwn = Object.prototype.hasOwnProperty.call(object, key);
    if (!hasOwn) {
      const getter = object["get_" + String(key)];
      if (typeof getter === "function") return getter.call(object);
    }
  }
  const member = object[key];
  if (typeof member === "function") return __tsp_bind(object, key);
  return member;
}

function __tsp_member_get_optional(object, key) {
  if (object === null || object === undefined) return undefined;
  return __tsp_member_get(object, key);
}

function __tsp_call_method(object, key, args) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot call method "${String(key)}" of ${object}`);
  }
  if (key === "__tsp_for_in_keys") return __tsp_for_in_keys(object);
  if (key === "__tsp_dispose_if_present") {
    if (object && typeof object.dispose === "function") {
      return object.dispose();
    }
    return undefined;
  }
  const member = __tsp_member_get(object, key);
  if (typeof member !== "function") __tsp_trap(`member "${String(key)}" is not a method`);
  return member.apply(object, args);
}

function __tsp_for_in_keys(value) {
  if (value === null || value === undefined) return [];
  if (typeof value === "object" || typeof value === "string") return Object.keys(value);
  return [];
}

function __tsp_call_method_optional(object, key, args) {
  if (object === null || object === undefined) return undefined;
  return __tsp_call_method(object, key, args);
}

function __tsp_call(callee, args) {
  if (typeof callee !== "function") {
    __tsp_trap(`value is not callable: ${__tsp_str(callee)}`);
  }
  if (callee.__tsp_is_class === true) return __tsp_new(callee, null, args);
  return callee(...args);
}

// ----- Classes and construction -----

function __tsp_select_constructor(Class, args) {
  const constructors = Class.__tsp_ctors;
  if (!constructors || constructors.length === 0) return null;
  for (const constructor of constructors) {
    const minimum = constructor.__tsp_min_args ?? 0;
    const maximum = constructor.__tsp_max_args ?? Infinity;
    if (args.length >= minimum && args.length <= maximum) return constructor;
  }
  return constructors[0];
}

function __tsp_init_fields(Class, self) {
  let done = __tsp_field_state.get(self);
  if (!done) {
    done = new Set();
    __tsp_field_state.set(self, done);
  }
  if (done.has(Class)) return;
  done.add(Class);
  if (typeof Class.__tsp_init_fields === "function") Class.__tsp_init_fields.call(self);
}

function __tsp_construct_base(Class, self, args) {
  const Base = Object.getPrototypeOf(Class);
  if (!Base || Base.__tsp_is_class !== true) return;
  const constructor = __tsp_select_constructor(Base, args);
  if (constructor) {
    __tsp_invoke_constructor(Base, self, constructor, args);
    return;
  }
  __tsp_construct_base(Base, self, args);
  __tsp_init_fields(Base, self);
}

function __tsp_invoke_constructor(Class, self, constructor, args) {
  if (constructor.__tsp_calls_super !== true) {
    __tsp_construct_base(Class, self, args);
    __tsp_init_fields(Class, self);
  }
  constructor.apply(self, args);
}

function __tsp_new(Class, constructor, args) {
  if (typeof Class !== "function") __tsp_trap("value is not constructible");
  const self = Object.create(Class.prototype);
  const selected = constructor ?? __tsp_select_constructor(Class, args);
  if (selected) {
    __tsp_invoke_constructor(Class, self, selected, args);
    return self;
  }
  __tsp_construct_base(Class, self, args);
  __tsp_init_fields(Class, self);
  return self;
}

function __tsp_super_construct(self, DerivedClass, args) {
  const Base = Object.getPrototypeOf(DerivedClass);
  if (Base && Base.__tsp_is_class === true) {
    const constructor = __tsp_select_constructor(Base, args);
    if (constructor) {
      __tsp_invoke_constructor(Base, self, constructor, args);
    } else {
      __tsp_construct_base(Base, self, args);
      __tsp_init_fields(Base, self);
    }
  }
  __tsp_init_fields(DerivedClass, self);
}

function __tsp_super_method(self, DerivedClass, key, args) {
  const Base = Object.getPrototypeOf(DerivedClass);
  if (!Base) __tsp_trap(`member "${String(key)}" not found on super`);
  const holder = typeof self === "function" ? Base : Base.prototype;
  const method = holder[key];
  if (typeof method !== "function") __tsp_trap(`super member "${String(key)}" is not a method`);
  return method.apply(self, args);
}

function __tsp_super_get(self, DerivedClass, key) {
  const Base = Object.getPrototypeOf(DerivedClass);
  if (!Base) __tsp_trap(`member "${String(key)}" not found on super`);
  const holder = typeof self === "function" ? Base : Base.prototype;
  const member = holder[key];
  return typeof member === "function" ? member.bind(self) : member;
}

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
      const value = Number(trimmed);
      if (Number.isNaN(value)) {
        reject(new Error(`Float.parse: invalid float "${text}"`));
        return;
      }
      resolve(value);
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

function __tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond) {
  if (!Number.isInteger(year) || !Number.isInteger(monthIndex) || !Number.isInteger(day)) return false;
  if (!Number.isInteger(hour) || !Number.isInteger(minute) || !Number.isInteger(second) || !Number.isInteger(millisecond)) return false;
  if (year < -271821 || year > 275760) return false;
  if (monthIndex < 0 || monthIndex > 11) return false;
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 59) return false;
  if (millisecond < 0 || millisecond > 999) return false;
  const days = __tsp_days_in_month(year, monthIndex);
  return day >= 1 && day <= days;
}

function __tsp_days_in_month(year, monthIndex) {
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const lengths = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
  return lengths[monthIndex];
}

function __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) {
  const date = new Date(0);
  date.setUTCFullYear(year, monthIndex, day);
  date.setUTCHours(hour, minute, second, millisecond);
  return date.getTime();
}

function __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond) {
  const date = new Date(0);
  date.setFullYear(year, monthIndex, day);
  date.setHours(hour, minute, second, millisecond);
  return date.getTime();
}

function __tsp_month_index(value, label) {
  if (value && value.__tsp_enum === true && value.enumId === __TSP_MONTH_ENUM) {
    return Number(value.tag);
  }
  if (typeof value === "bigint") return Number(value) - 1;
  if (typeof value === "number") return value - 1;
  __tsp_trap(`${label} must be a Month`);
}

function __tsp_date_from_parts(year, monthIndex, day, hour, minute, second, millisecond, offsetMinutes) {
  if (!__tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond)) {
    return null;
  }
  let millis;
  if (offsetMinutes === undefined || offsetMinutes === null) {
    millis = __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond);
  } else {
    if (!Number.isInteger(offsetMinutes)) return null;
    millis =
      __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) - offsetMinutes * 60000;
  }
  if (!Number.isFinite(millis) || Math.abs(millis) > 8640000000000000) return null;
  return millis;
}

function __tsp_parse_iso(text) {
  const match = /^([+-]\d{6}|\d{4})-(\d{2})-(\d{2})(?:[Tt](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(?:([Zz])|([+-])(\d{2}):?(\d{2}))?)?$/.exec(text);
  if (!match) return null;
  const year = Number(match[1]);
  const monthIndex = Number(match[2]) - 1;
  const day = Number(match[3]);
  const hasTime = match[4] !== undefined;
  if (match[2] === "00" || match[3] === "00") return null;
  const hour = hasTime ? Number(match[4]) : 0;
  const minute = hasTime ? Number(match[5]) : 0;
  const second = match[6] !== undefined ? Number(match[6]) : 0;
  let millisecond = 0;
  if (match[7] !== undefined) {
    millisecond = Number((match[7] + "000").slice(0, 3));
  }
  if (!__tsp_date_is_valid_parts(year, monthIndex, day, hour, minute, second, millisecond)) return null;
  if (!hasTime) {
    return __tsp_utc_millis(year, monthIndex, day, 0, 0, 0, 0);
  }
  if (match[8] !== undefined) {
    return __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond);
  }
  if (match[9] !== undefined) {
    const offsetHour = Number(match[10]);
    const offsetMinute = Number(match[11]);
    if (offsetHour > 23 || offsetMinute > 59) return null;
    const offset = (offsetHour * 60 + offsetMinute) * (match[9] === "-" ? -1 : 1);
    return __tsp_utc_millis(year, monthIndex, day, hour, minute, second, millisecond) - offset * 60000;
  }
  return __tsp_local_millis(year, monthIndex, day, hour, minute, second, millisecond);
}

class __TspDate {
  constructor(milliseconds, utc) {
    this._milliseconds = milliseconds;
    this._utc = utc === true;
  }
  getTimestamp() {
    return BigInt(Math.trunc(this._milliseconds));
  }
  _local() {
    return new Date(this._milliseconds);
  }
  _components() {
    const date = this._local();
    if (this._utc) {
      return [
        date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate(), date.getUTCDay(),
        date.getUTCHours(), date.getUTCMinutes(), date.getUTCSeconds(), date.getUTCMilliseconds(),
      ];
    }
    return [
      date.getFullYear(), date.getMonth(), date.getDate(), date.getDay(),
      date.getHours(), date.getMinutes(), date.getSeconds(), date.getMilliseconds(),
    ];
  }
  getYear() {
    return BigInt(this._components()[0]);
  }
  getMonth() {
    return __tsp_enum(__TSP_MONTH_ENUM, this._components()[1]);
  }
  getDay() {
    return BigInt(this._components()[2]);
  }
  getWeekday() {
    const weekday = this._components()[3];
    return __tsp_enum(__TSP_WEEKDAY_ENUM, weekday === 0 ? 6 : weekday - 1);
  }
  getHour() {
    return BigInt(this._components()[4]);
  }
  getMinute() {
    return BigInt(this._components()[5]);
  }
  getSecond() {
    return BigInt(this._components()[6]);
  }
  getMillisecond() {
    return BigInt(this._components()[7]);
  }
  getTimezoneOffsetMinutes() {
    return BigInt(this._local().getTimezoneOffset());
  }
  toUtc() {
    return new __TspDate(this._milliseconds, true);
  }
  toLocal() {
    return new __TspDate(this._milliseconds, false);
  }
  toIsoString() {
    const date = new Date(this._milliseconds);
    if (Number.isNaN(date.getTime())) __tsp_trap("invalid Date");
    return date.toISOString();
  }
  addMilliseconds(milliseconds) {
    return new __TspDate(this._milliseconds + Number(__tsp_i64(milliseconds)), this._utc);
  }
  _derive(year, monthIndex, day, hour, minute, second, millisecond) {
    return new Promise((resolve, reject) => {
      const millis = __tsp_date_from_parts(year, monthIndex, day, hour, minute, second, millisecond, undefined);
      if (millis === null) reject(new Error("Date: invalid calendar date"));
      else resolve(new __TspDate(millis, this._utc));
    });
  }
  _deriveLocal(replacer) {
    return new Promise((resolve, reject) => {
      const [year, monthIndex, day, , hour, minute, second, millisecond] = this._components();
      const next = replacer(year, monthIndex, day, hour, minute, second, millisecond);
      const millis = __tsp_date_from_parts(
        next[0], next[1], next[2], next[3], next[4], next[5], next[6], this._utc ? 0 : undefined
      );
      if (millis === null) reject(new Error("Date: invalid calendar date"));
      else resolve(new __TspDate(millis, this._utc));
    });
  }
  withYear(year) {
    const value = Number(__tsp_i64(year));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [value, mo, d, h, mi, s, ms]);
  }
  withMonth(month) {
    const value = __tsp_month_index(month, "month");
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, value, d, h, mi, s, ms]);
  }
  withDay(day) {
    const value = Number(__tsp_i64(day));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, value, h, mi, s, ms]);
  }
  withHour(hour) {
    const value = Number(__tsp_i64(hour));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, value, mi, s, ms]);
  }
  withMinute(minute) {
    const value = Number(__tsp_i64(minute));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, value, s, ms]);
  }
  withSecond(second) {
    const value = Number(__tsp_i64(second));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, mi, value, ms]);
  }
  withMillisecond(millisecond) {
    const value = Number(__tsp_i64(millisecond));
    return this._deriveLocal((y, mo, d, h, mi, s, ms) => [y, mo, d, h, mi, s, value]);
  }
  equals(other) {
    return other instanceof __TspDate && other._milliseconds === this._milliseconds;
  }
  compareTo(other) {
    if (!(other instanceof __TspDate)) __tsp_trap("compareTo expects a Date");
    const tag = this._milliseconds < other._milliseconds ? 0 : this._milliseconds > other._milliseconds ? 2 : 1;
    return __tsp_enum(__TSP_ORDERING_ENUM, tag);
  }
  hashCode() {
    return BigInt(Math.trunc(this._milliseconds));
  }
  toString() {
    return this.toIsoString();
  }
}

const __tsp_date_namespace = {
  now() {
    return new __TspDate(Date.now());
  },
  utc() {
    return new __TspDate(Date.now(), true);
  },
  timestamp() {
    return BigInt(Date.now());
  },
  fromTimestamp(milliseconds) {
    return new __TspDate(Number(__tsp_i64(milliseconds)));
  },
  parse(text) {
    return new Promise((resolve, reject) => {
      const source = String(text);
      const value = __tsp_parse_iso(source);
      if (value === null) reject(new Error(`Date.parse: invalid date "${source}"`));
      else resolve(new __TspDate(value));
    });
  },
  create(year, month, day, hour, minute, second, millisecond, offsetMinutes) {
    return new Promise((resolve, reject) => {
      const y = Number(__tsp_i64(year));
      const mo = __tsp_month_index(month, "month");
      const d = Number(__tsp_i64(day));
      const h = hour === undefined ? 0 : Number(__tsp_i64(hour));
      const mi = minute === undefined ? 0 : Number(__tsp_i64(minute));
      const s = second === undefined ? 0 : Number(__tsp_i64(second));
      const ms = millisecond === undefined ? 0 : Number(__tsp_i64(millisecond));
      const offset = offsetMinutes === undefined ? undefined : Number(__tsp_i64(offsetMinutes));
      const millis = __tsp_date_from_parts(y, mo, d, h, mi, s, ms, offset);
      if (millis === null) reject(new Error("Date.create: invalid calendar date"));
      else resolve(new __TspDate(millis));
    });
  },
};

function __tsp_json_value(tag, ...payload) {
  return __tsp_enum(__TSP_JSON_VALUE_ENUM, tag, ...payload);
}

// Converts a host JSON value produced by `JSON.parse` into a `JsonValue` tree.
function __tsp_json_from_host(value) {
  if (value === null) return __tsp_json_value(0);
  if (typeof value === "boolean") return __tsp_json_value(1, value);
  if (typeof value === "number") return __tsp_json_value(2, value);
  if (typeof value === "string") return __tsp_json_value(3, value);
  if (Array.isArray(value)) {
    return __tsp_json_value(4, value.map(__tsp_json_from_host));
  }
  const entries = new __TspMap();
  for (const key of Object.keys(value)) {
    entries.set(key, __tsp_json_from_host(value[key]));
  }
  return __tsp_json_value(5, entries);
}

function __tsp_json_expect_payload(value, tag, label) {
  if (!value || value.__tsp_enum !== true || value.enumId !== __TSP_JSON_VALUE_ENUM || value.tag !== tag) {
    throw new Error(`Json.stringify: expected ${label}`);
  }
  return value.payload[0];
}

// Converts a `JsonValue` tree into plain host JSON data for `JSON.stringify`.
function __tsp_json_to_host(value, active) {
  if (!value || value.__tsp_enum !== true || value.enumId !== __TSP_JSON_VALUE_ENUM) {
    throw new Error("Json.stringify: value is not a JsonValue");
  }
  switch (value.tag) {
    case 0:
      return null;
    case 1: {
      const payload = __tsp_json_expect_payload(value, 1, "JsonValue.Boolean");
      if (typeof payload !== "boolean") throw new Error("JsonValue.Boolean expects a Boolean payload");
      return payload;
    }
    case 2: {
      const payload = __tsp_json_expect_payload(value, 2, "JsonValue.Number");
      let number;
      if (typeof payload === "bigint") number = Number(payload);
      else if (typeof payload === "number") number = payload;
      else throw new Error("JsonValue.Number expects a Float payload");
      if (!Number.isFinite(number)) throw new Error("Json.stringify: non-finite number");
      return number;
    }
    case 3: {
      const payload = __tsp_json_expect_payload(value, 3, "JsonValue.String");
      if (typeof payload !== "string") throw new Error("JsonValue.String expects a String payload");
      return payload;
    }
    case 4: {
      const payload = __tsp_json_expect_payload(value, 4, "JsonValue.Array");
      if (!Array.isArray(payload)) throw new Error("JsonValue.Array expects an Array payload");
      if (active.has(value)) throw new Error("Json.stringify: cyclic structure");
      active.add(value);
      try {
        return payload.map((item) => __tsp_json_to_host(item, active));
      } finally {
        active.delete(value);
      }
    }
    case 5: {
      const payload = __tsp_json_expect_payload(value, 5, "JsonValue.Object");
      if (!(payload instanceof __TspMap || payload instanceof Map)) {
        throw new Error("JsonValue.Object expects a Map payload");
      }
      if (active.has(value)) throw new Error("Json.stringify: cyclic structure");
      active.add(value);
      try {
        const object = {};
        for (const [key, item] of payload.entries()) {
          if (typeof key !== "string") throw new Error("JsonValue.Object keys must be Strings");
          Object.defineProperty(object, key, {
            value: __tsp_json_to_host(item, active),
            enumerable: true,
            writable: true,
            configurable: true,
          });
        }
        return object;
      } finally {
        active.delete(value);
      }
    }
    default:
      throw new Error("Json.stringify: value is not a JsonValue");
  }
}

const __tsp_json = {
  parse(text) {
    return new Promise((resolve, reject) => {
      if (typeof text !== "string") {
        reject(new Error("Json.parse expects a String"));
        return;
      }
      let parsed;
      try {
        parsed = JSON.parse(text);
      } catch (error) {
        reject(new Error(`Json.parse failed: ${error.message}`));
        return;
      }
      resolve(__tsp_json_from_host(parsed));
    });
  },
  stringify(value, indent) {
    return new Promise((resolve, reject) => {
      try {
        const space = __tsp_optional_int(indent, "indent");
        const host = __tsp_json_to_host(value, new Set());
        resolve(JSON.stringify(host, null, space));
      } catch (error) {
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  },
};

const __tsp_json_value_namespace = {
  Null() {
    return __tsp_json_value(0);
  },
  Boolean(value) {
    return __tsp_json_value(1, Boolean(value));
  },
  Number(value) {
    return __tsp_json_value(2, Number(value));
  },
  String(value) {
    return __tsp_json_value(3, String(value));
  },
  Array(items) {
    return __tsp_json_value(4, __tsp_to_array(items));
  },
  Object(entries) {
    const map = new __TspMap();
    if (entries !== undefined && entries !== null) {
      for (const [key, item] of entries.entries()) {
        map.set(String(key), item);
      }
    }
    return __tsp_json_value(5, map);
  },
};

function __tsp_encoding_bytes(value) {
  return __tsp_to_array(value).map((item) => Number(item) & 0xff);
}

function __tsp_encoding_alphabet(value) {
  if (value === undefined || value === null) return 0;
  if (value && value.__tsp_enum === true) return Number(value.tag);
  if (typeof value === "bigint") return Number(value);
  if (typeof value === "number") return value;
  return 0;
}

function __tsp_base64_encode_bytes(bytes, alphabet) {
  const table =
    alphabet === 1
      ? "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
      : "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let out = "";
  for (let index = 0; index < bytes.length; index += 3) {
    const b0 = bytes[index];
    const b1 = index + 1 < bytes.length ? bytes[index + 1] : 0;
    const b2 = index + 2 < bytes.length ? bytes[index + 2] : 0;
    out += table[b0 >> 2];
    out += table[((b0 & 3) << 4) | (b1 >> 4)];
    out += index + 1 < bytes.length ? table[((b1 & 15) << 2) | (b2 >> 6)] : "=";
    out += index + 2 < bytes.length ? table[b2 & 63] : "=";
  }
  return out;
}

function __tsp_base64_decode_bytes(text, alphabet) {
  if (typeof text !== "string") return null;
  if (text.length % 4 !== 0) return null;
  const standard = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const urlsafe = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  const table = alphabet === 1 ? urlsafe : standard;
  const bytes = [];
  for (let index = 0; index < text.length; index += 4) {
    const chunk = text.slice(index, index + 4);
    let padding = 0;
    for (let j = 0; j < 4; j += 1) {
      const ch = chunk[j];
      const isLastChunk = index + 4 === text.length;
      if (ch === "=") {
        if (!isLastChunk || j < 2) return null;
        if (j === 2 && chunk[3] !== "=") return null;
        padding += 1;
      } else {
        if (padding > 0) return null;
        if (table.indexOf(ch) < 0) return null;
      }
    }
    const values = [0, 0, 0, 0];
    for (let j = 0; j < 4; j += 1) {
      values[j] = chunk[j] === "=" ? 0 : table.indexOf(chunk[j]);
    }
    const n = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
    bytes.push((n >> 16) & 0xff);
    if (padding < 2) bytes.push((n >> 8) & 0xff);
    if (padding < 1) bytes.push(n & 0xff);
  }
  return bytes;
}

const __tsp_base64 = Object.freeze({
  encode(value, alphabet) {
    const bytes = __tsp_encoding_bytes(value);
    return __tsp_base64_encode_bytes(bytes, __tsp_encoding_alphabet(alphabet));
  },
  decode(text, alphabet) {
    return new Promise((resolve, reject) => {
      const bytes = __tsp_base64_decode_bytes(String(text), __tsp_encoding_alphabet(alphabet));
      if (bytes === null) reject(new Error("Base64.decode: invalid base64 text"));
      else resolve(bytes.map((byte) => BigInt(byte)));
    });
  },
  encodeString(text) {
    return globalThis.Buffer.from(String(text), "utf8").toString("base64");
  },
  decodeString(text) {
    return globalThis.Buffer.from(String(text), "base64").toString("utf8");
  },
});

const __tsp_text_encoding = Object.freeze({
  encode(text) {
    return [...globalThis.Buffer.from(String(text), "utf8")].map((byte) => BigInt(byte));
  },
  decode(bytes) {
    return new Promise((resolve, reject) => {
      try {
        const decoded = new TextDecoder("utf-8", { fatal: true }).decode(
          Uint8Array.from(__tsp_encoding_bytes(bytes))
        );
        resolve(decoded);
      } catch (error) {
        reject(new Error("TextEncoding.decode: invalid UTF-8"));
      }
    });
  },
  encodeUtf8(text) {
    return this.encode(text);
  },
  decodeUtf8(bytes) {
    return this.decode(bytes);
  },
});

const __tsp_process = Object.freeze({
  getCurrentProcess() {
    return __tsp_process;
  },
  getArguments() {
    return globalThis.process ? globalThis.process.argv.slice(1) : [];
  },
  getEnvironmentVariable(name) {
    if (!globalThis.process || !globalThis.process.env) return undefined;
    const key = String(name);
    if (Object.prototype.hasOwnProperty.call(globalThis.process.env, key)) {
      return globalThis.process.env[key];
    }
    return undefined;
  },
  getCurrentWorkingDirectory() {
    return globalThis.process ? globalThis.process.cwd() : "";
  },
  exit(code = 0n) {
    globalThis.process.exit(__tsp_int_count(code, "exit code"));
  },
});

class __TspTimer {
  constructor(handle, milliseconds) {
    this._handle = handle;
    this._milliseconds = milliseconds;
    this.active = true;
  }
  dispose() {
    if (!this.active) return;
    globalThis.clearTimeout(this._handle);
    globalThis.clearInterval(this._handle);
    this.active = false;
  }
  reset(milliseconds) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer duration must be non-negative");
    this._milliseconds = delay;
  }
}

const __tsp_timer_namespace = {
  sleep(milliseconds, signal) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.sleep duration must be non-negative");
    if (signal !== undefined && signal !== null) {
      if (signal.aborted) return Promise.reject(signal.reason ?? new Error("timer aborted"));
      return new Promise((resolve, reject) => {
        const handle = globalThis.setTimeout(() => {
          signal._listeners.delete(onAbort);
          resolve(undefined);
        }, delay);
        const onAbort = () => {
          globalThis.clearTimeout(handle);
          reject(signal.reason ?? new Error("timer aborted"));
        };
        signal._listeners.add(onAbort);
      });
    }
    return new Promise((resolve) => {
      globalThis.setTimeout(() => resolve(undefined), delay);
    });
  },
  timeout(milliseconds, task) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.timeout duration must be non-negative");
    if (task !== null && typeof task === "object" && typeof task.then === "function") {
      return new Promise((resolve, reject) => {
        const handle = globalThis.setTimeout(() => reject(new Error("timer timed out")), delay);
        task.then(
          (value) => {
            globalThis.clearTimeout(handle);
            resolve(value);
          },
          (error) => {
            globalThis.clearTimeout(handle);
            reject(error);
          }
        );
      });
    }
    let timer;
    const handle = globalThis.setTimeout(() => {
      timer.active = false;
      if (typeof task === "function") task();
    }, delay);
    timer = new __TspTimer(handle, delay);
    return timer;
  },
  interval(milliseconds, signal) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("Timer.interval duration must be non-negative");
    let counter = 0n;
    let pending = null;
    let disposed = false;
    let handle = null;
    const dispose = () => {
      if (disposed) return;
      disposed = true;
      if (handle !== null) globalThis.clearTimeout(handle);
      if (pending) pending = null;
    };
    if (signal !== undefined && signal !== null) {
      if (signal.aborted) dispose();
      else signal._listeners.add(dispose);
    }
    const nextTick = () =>
      new Promise((resolve) => {
        if (disposed) {
          resolve(__tsp_iterator_result(false, undefined));
          return;
        }
        handle = globalThis.setTimeout(() => {
          handle = null;
          const value = counter;
          counter += 1n;
          resolve(__tsp_iterator_result(true, value));
        }, delay);
      });
    return {
      next: nextTick,
      iterator() {
        return this;
      },
      dispose,
    };
  },
};

class __TspAbortSignal {
  constructor() {
    this.aborted = false;
    this.reason = undefined;
    this._listeners = new Set();
  }
  onAbort(listener) {
    if (this.aborted) {
      listener(this.reason);
      return { dispose() {} };
    }
    this._listeners.add(listener);
    return {
      dispose: () => {
        this._listeners.delete(listener);
      },
    };
  }
  waitAborted() {
    if (this.aborted) return Promise.resolve(this.reason);
    return new Promise((resolve) => {
      this._listeners.add(() => resolve(this.reason));
    });
  }
}

class __TspAbortController {
  constructor() {
    this.signal = new __TspAbortSignal();
  }
  abort(reason) {
    if (this.signal.aborted) return;
    this.signal.aborted = true;
    this.signal.reason = reason;
    for (const listener of [...this.signal._listeners]) listener(reason);
    this.signal._listeners.clear();
  }
  dispose() {
    this.abort();
  }
}

function __tsp_abort_controller_constructor() {
  return new __TspAbortController();
}

const __tsp_abort_signal_namespace = {
  abort(reason) {
    const controller = new __TspAbortController();
    controller.abort(reason);
    return controller.signal;
  },
  timeout(milliseconds) {
    const delay = __tsp_int_count(milliseconds, "milliseconds");
    if (delay < 0) __tsp_trap("AbortSignal.timeout duration must be non-negative");
    const controller = new __TspAbortController();
    globalThis.setTimeout(() => controller.abort(new Error("aborted by timeout")), delay);
    return controller.signal;
  },
  any(signals) {
    const controller = new __TspAbortController();
    for (const signal of __tsp_to_array(signals)) {
      if (signal.aborted) {
        controller.abort(signal.reason);
        return controller.signal;
      }
      signal.onAbort((reason) => controller.abort(reason));
    }
    return controller.signal;
  },
};

function __tsp_regexp_constructor(pattern, flags) {
  try {
    return new RegExp(String(pattern), flags === undefined ? "" : String(flags));
  } catch (error) {
    __tsp_trap(`invalid regular expression: ${error.message}`);
  }
}
__tsp_regexp_constructor.parse = function parse(pattern, flags) {
  return new Promise((resolve, reject) => {
    try {
      resolve(new RegExp(String(pattern), flags === undefined ? "" : String(flags)));
    } catch (error) {
      reject(new Error(`RegExp.parse failed: ${error.message}`));
    }
  });
};
__tsp_regexp_constructor.escape = function escape(text) {
  return String(text).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
};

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

const __tsp_iterator_namespace = {
  from(iterable) {
    if (iterable !== null && typeof iterable === "object" && typeof iterable.next === "function") return iterable;
    const values = __tsp_to_array(iterable);
    let index = 0;
    return {
      next() {
        if (index >= values.length) return __tsp_iterator_result(false, undefined);
        const value = values[index];
        index += 1;
        return __tsp_iterator_result(true, value);
      },
      iterator() {
        return this;
      },
    };
  },
  concat(...iterables) {
    const values = [];
    for (const iterable of iterables) {
      __tsp_iterate(iterable, (value) => values.push(value));
    }
    return __tsp_iterator_namespace.from(values);
  },
};

const __tsp_std = {
  Console: __tsp_console,
  Int: __tsp_int_namespace,
  Float: __tsp_float_namespace,
  String: __tsp_string_namespace,
  Boolean: Object.freeze({}),
  Object: Object.freeze({}),
  Error: __tsp_error_constructor,
  RegExp: __tsp_regexp_constructor,
  Array: __tsp_array_namespace,
  Map: __tsp_map_constructor,
  Set: __tsp_set_constructor,
  Promise: __tsp_promise_namespace,
  Math: __tsp_math,
  Date: __tsp_date_namespace,
  Json: __tsp_json,
  JsonValue: __tsp_json_value_namespace,
  Base64: Object.freeze({
    ...__tsp_base64,
    Alphabet: Object.freeze({
      Standard: __tsp_enum(__TSP_BASE64_ALPHABET_ENUM, 0),
      UrlSafe: __tsp_enum(__TSP_BASE64_ALPHABET_ENUM, 1),
    }),
  }),
  TextEncoding: Object.freeze({
    ...__tsp_text_encoding,
    Utf8: __tsp_enum(__TSP_TEXT_ENCODING_ENUM, 0),
  }),
  Process: __tsp_process,
  Timer: __tsp_timer_namespace,
  AbortController: __tsp_abort_controller_constructor,
  AbortSignal: __tsp_abort_signal_namespace,
  Iterator: __tsp_iterator_namespace,
  Ordering: Object.freeze({
    Less: __tsp_enum(__TSP_ORDERING_ENUM, 0),
    Equal: __tsp_enum(__TSP_ORDERING_ENUM, 1),
    Greater: __tsp_enum(__TSP_ORDERING_ENUM, 2),
    Unordered: __tsp_enum(__TSP_ORDERING_ENUM, 3),
  }),
  Month: Object.freeze({
    January: __tsp_enum(__TSP_MONTH_ENUM, 0),
    February: __tsp_enum(__TSP_MONTH_ENUM, 1),
    March: __tsp_enum(__TSP_MONTH_ENUM, 2),
    April: __tsp_enum(__TSP_MONTH_ENUM, 3),
    May: __tsp_enum(__TSP_MONTH_ENUM, 4),
    June: __tsp_enum(__TSP_MONTH_ENUM, 5),
    July: __tsp_enum(__TSP_MONTH_ENUM, 6),
    August: __tsp_enum(__TSP_MONTH_ENUM, 7),
    September: __tsp_enum(__TSP_MONTH_ENUM, 8),
    October: __tsp_enum(__TSP_MONTH_ENUM, 9),
    November: __tsp_enum(__TSP_MONTH_ENUM, 10),
    December: __tsp_enum(__TSP_MONTH_ENUM, 11),
  }),
  Weekday: Object.freeze({
    Monday: __tsp_enum(__TSP_WEEKDAY_ENUM, 0),
    Tuesday: __tsp_enum(__TSP_WEEKDAY_ENUM, 1),
    Wednesday: __tsp_enum(__TSP_WEEKDAY_ENUM, 2),
    Thursday: __tsp_enum(__TSP_WEEKDAY_ENUM, 3),
    Friday: __tsp_enum(__TSP_WEEKDAY_ENUM, 4),
    Saturday: __tsp_enum(__TSP_WEEKDAY_ENUM, 5),
    Sunday: __tsp_enum(__TSP_WEEKDAY_ENUM, 6),
  }),
};
Object.assign(__tsp_std, __tsp_math);
__tsp_register_enum(__TSP_ITERATOR_RESULT_ENUM, "IteratorResult", true, ["Yield", "Done"]);
__tsp_register_enum(__TSP_JSON_VALUE_ENUM, "JsonValue", true, ["Null", "Boolean", "Number", "String", "Array", "Object"]);
__tsp_register_enum(__TSP_ORDERING_ENUM, "Ordering", false, ["Less", "Equal", "Greater", "Unordered"]);
__tsp_register_enum(__TSP_MONTH_ENUM, "Month", false, ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]);
__tsp_register_enum(__TSP_WEEKDAY_ENUM, "Weekday", false, ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]);
__tsp_register_enum(__TSP_BASE64_ALPHABET_ENUM, "Alphabet", false, ["Standard", "UrlSafe"]);
__tsp_register_enum(__TSP_TEXT_ENCODING_ENUM, "TextEncoding", false, ["Utf8"]);
"###;
