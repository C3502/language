// ----- Member access, method binding, and indexing -----

const __tsp_member_cache = new WeakMap();
const __tsp_field_state = new WeakMap();
const __tsp_regexp_metadata = new WeakMap();
const __tsp_regexp_cursors = new WeakMap();

function __tsp_regexp_last_index(regexp) {
  const stored = __tsp_regexp_cursors.get(regexp);
  return stored === undefined ? BigInt(regexp.lastIndex) : stored;
}

function __tsp_regexp_set_last_index(regexp, value) {
  __tsp_regexp_cursors.set(regexp, value);
}

function __tsp_regexp_sync_last_index(regexp) {
  __tsp_regexp_cursors.set(regexp, BigInt(regexp.lastIndex));
}

function __tsp_regexp_groups(groups, convertRange) {
  if (groups === undefined || groups === null) return undefined;
  const result = new Map();
  for (const name of Object.keys(groups)) {
    const value = groups[name];
    result.set(
      name,
      convertRange && Array.isArray(value) ? [BigInt(value[0]), BigInt(value[1])] : value
    );
  }
  return result;
}

function __tsp_regexp_match(result) {
  if (result === null || result === undefined) return result;
  if (!Array.isArray(result) || !Object.prototype.hasOwnProperty.call(result, "index")) return result;
  const match = Array.prototype.slice.call(result);
  const metadata = {
    index: BigInt(result.index),
    input: result.input,
    groups: __tsp_regexp_groups(result.groups, false),
    indices: undefined,
  };
  if (result.indices !== undefined) {
    const source = result.indices;
    const indices = [];
    for (let index = 0; index < source.length; index += 1) {
      const range = source[index];
      indices.push(Array.isArray(range) ? [BigInt(range[0]), BigInt(range[1])] : undefined);
    }
    __tsp_regexp_metadata.set(indices, {
      groups: __tsp_regexp_groups(source.groups, true),
    });
    metadata.indices = indices;
  }
  __tsp_regexp_metadata.set(match, metadata);
  return match;
}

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

// The index is a compiler-selected overload, not a source argument.
function __tsp_method_group(receiver, slots, optional, owner) {
  if (receiver === null || receiver === undefined) {
    if (optional) return undefined;
    __tsp_trap("cannot bind a method of null or undefined");
  }
  const key = JSON.stringify(slots);
  const cache = __tsp_cache_computed(owner ?? receiver, "[overloads]", () => new WeakMap());
  let groups = cache.get(receiver);
  if (!groups) cache.set(receiver, groups = new Map());
  if (groups.has(key)) return groups.get(key);
  const selector = index => {
    const slot = slots[__tsp_int_count(index, "overload index")];
    if (slot === undefined) __tsp_trap("invalid overload projection");
    return owner === undefined ? __tsp_member_get(receiver, slot) : __tsp_super_get(receiver, owner, slot);
  };
  groups.set(key, selector);
  return selector;
}

function __tsp_member_set(object, key, value) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot set member "${String(key)}" of ${object}`);
  }
  if (object instanceof RegExp && key === "lastIndex") {
    __tsp_regexp_set_last_index(object, __tsp_i64(value));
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
  if (typeof value === "number" && Number.isSafeInteger(value)) return value;
  __tsp_trap(`${label} must be an Int`);
}

function __tsp_optional_int(value, label) {
  return value === undefined ? undefined : __tsp_int_count(value, label);
}

// Array mutators accept logical Int positions/counts. Keep them exact as BigInt
// until clamping against the (safe, host-sized) JavaScript array length.
function __tsp_mutation_bound(value, length, label, defaultValue = 0) {
  if (value === undefined) return defaultValue;
  const index = __tsp_position(value, length, true);
  return index <= 0n ? 0 : index >= BigInt(length) ? length : Number(index);
}

function __tsp_mutation_count(value, limit, label) {
  const count = __tsp_position(value, 0, false);
  return count <= 0n ? 0 : count >= BigInt(limit) ? limit : Number(count);
}

// Keep logical Int indices exact until the collection gives us a safe bound.
function __tsp_position(value, length, relative) {
  if (typeof value === "number" && Number.isSafeInteger(value)) value = BigInt(value);
  if (typeof value !== "bigint") __tsp_trap("position must be an Int");
  return relative && value < 0n ? BigInt(length) + value : value;
}

function __tsp_bound(value, length, relative = false) {
  if (value === undefined) return undefined;
  const index = __tsp_position(value, length, relative);
  return index <= 0n ? 0 : index >= BigInt(length) ? length : Number(index);
}

function __tsp_element_index(value, length, relative = false) {
  const index = __tsp_position(value, length, relative);
  return index < 0n || index >= BigInt(length) ? undefined : Number(index);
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


function __tsp_member_get(object, key) {
  if (object === null || object === undefined) {
    __tsp_trap(`cannot read member "${String(key)}" of ${object}`);
  }
  if (typeof object === "object") {
    const regexpMetadata = __tsp_regexp_metadata.get(object);
    if (regexpMetadata && Object.prototype.hasOwnProperty.call(regexpMetadata, key)) {
      return regexpMetadata[key];
    }
  }
  if (typeof object === "string" && typeof __tsp_string_member === "function") return __tsp_string_member(object, key);
  if (typeof object === "number" && typeof __tsp_number_member === "function") return __tsp_number_member(object, key);
  if (typeof object === "bigint" && typeof __tsp_bigint_member === "function") return __tsp_bigint_member(object, key);
  if (typeof object === "boolean" && typeof __tsp_boolean_member === "function") return __tsp_boolean_member(object, key);
  if (Array.isArray(object) && typeof __tsp_array_member === "function") return __tsp_array_member(object, key);
  if (typeof __tsp_map_member === "function" && __tsp_is_map(object)) return __tsp_map_member(object, key);
  if (typeof __tsp_set_member === "function" && __tsp_is_set(object)) return __tsp_set_member(object, key);
  if (object instanceof RegExp && typeof __tsp_regexp_member === "function") return __tsp_regexp_member(object, key);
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
