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

  [Symbol.iterator]() {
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

function __tsp_map_group_by(items, callback) {
  const result = new __TspMap();
  let index = 0n;
  __tsp_iterate(items, (item) => {
    const key = callback(item, index);
    const group = result.get(key);
    if (group === undefined) {
      result.set(key, [item]);
    } else {
      group.push(item);
    }
    index += 1n;
  });
  return result;
};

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

  [Symbol.iterator]() {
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


function __tsp_map_constructor(iterable) {
  return new __TspMap(iterable);
}

__tsp_map_constructor.groupBy = __tsp_map_group_by;

function __tsp_set_constructor(iterable) {
  return new __TspSet(iterable);
}

__tsp_std.Map = __tsp_map_constructor;
__tsp_std.Set = __tsp_set_constructor;
