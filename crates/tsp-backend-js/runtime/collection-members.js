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
  if (key === "toSpliced") {
    return __tsp_cache_computed(array, "toSpliced", () => (...args) => {
      const converted = args.slice();
      if (converted.length > 0) converted[0] = __tsp_optional_int(converted[0], "start");
      if (converted.length > 1) converted[1] = __tsp_optional_int(converted[1], "skipCount");
      return Array.prototype.toSpliced.apply(array, converted);
    });
  }
  if (key === "with") {
    return __tsp_cache_computed(array, "with", () => (index, value) => {
      const position = __tsp_int_count(index, "index");
      let normalized = position;
      if (normalized < 0) normalized += array.length;
      if (normalized < 0 || normalized >= array.length) {
        __tsp_trap(`array index out of bounds: ${position} (length ${array.length})`);
      }
      return Array.prototype.with.call(array, normalized, value);
    });
  }
  if (key === "clone") {
    return __tsp_cache_computed(array, "clone", () => () => Array.prototype.slice.call(array));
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
  if (key === "findIndex" || key === "findLastIndex" || key === "findFirstIndex") {
    return __tsp_cache_computed(array, key, () => (callback) => {
      const native = key === "findFirstIndex" ? "findIndex" : key;
      const index = Array.prototype[native].call(array, __tsp_index_callback(callback));
      return index === -1 ? -1n : BigInt(index);
    });
  }
  if (key === "findFirst") {
    return __tsp_cache_computed(array, "findFirst", () => (callback) =>
      Array.prototype.find.call(array, __tsp_index_callback(callback))
    );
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
  if (key === "source") return regexp.source;
  if (key === "flags") return regexp.flags;
  if (key === "global") return regexp.global;
  if (key === "ignoreCase") return regexp.ignoreCase;
  if (key === "multiline") return regexp.multiline;
  if (key === "dotAll") return regexp.dotAll;
  if (key === "sticky") return regexp.sticky;
  if (key === "unicode") return regexp.unicode;
  if (key === "test") {
    return (text) => regexp.test(text);
  }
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

