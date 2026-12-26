// ----- Array, Map, Set, and RegExp members -----

function __tsp_index_callback(callback) {
  return (value, index, array) => callback(value, BigInt(index), array);
}

function __tsp_reduce_callback(callback) {
  return (accumulator, value, index, array) => callback(accumulator, value, BigInt(index), array);
}

function __tsp_array_member(array, key) {
  if (key === "length") return BigInt(array.length);
  const regexpMetadata = __tsp_regexp_metadata.get(array);
  if (regexpMetadata && Object.prototype.hasOwnProperty.call(regexpMetadata, key)) {
    return regexpMetadata[key];
  }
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

function __tsp_regexp_last_index(regexp) {
  if (regexp.__tsp_last_index === undefined) regexp.__tsp_last_index = 0n;
  return regexp.__tsp_last_index;
}

function __tsp_regexp_sync_last_index(regexp) {
  regexp.__tsp_last_index = BigInt(regexp.lastIndex);
}

function __tsp_regexp_read_cursor(regexp, source) {
  const has_cursor = regexp.global || regexp.sticky;
  if (!has_cursor) return { proceed: true, host: 0 };
  const raw = __tsp_regexp_last_index(regexp);
  const length = BigInt(String(source).length);
  if (raw < 0n) return { proceed: true, host: 0 };
  if (raw > length) {
    regexp.__tsp_last_index = 0n;
    return { proceed: false, host: 0 };
  }
  return { proceed: true, host: Number(raw) };
}

function __tsp_regexp_exec_with_cursor(regexp, source, return_match) {
  const cursor = __tsp_regexp_read_cursor(regexp, source);
  if (!cursor.proceed) return { miss: true };
  regexp.lastIndex = cursor.host;
  if (return_match) {
    const result = regexp.exec(source);
    if (regexp.global || regexp.sticky) __tsp_regexp_sync_last_index(regexp);
    return result === null ? { miss: true } : { value: __tsp_regexp_match(result) };
  }
  const matched = regexp.test(source);
  if (regexp.global || regexp.sticky) __tsp_regexp_sync_last_index(regexp);
  return { matched };
}

function __tsp_regexp_member(regexp, key) {
  if (key === "lastIndex") return __tsp_regexp_last_index(regexp);
  if (key === "source") return regexp.source;
  if (key === "flags") return regexp.flags;
  if (key === "global") return regexp.global;
  if (key === "ignoreCase") return regexp.ignoreCase;
  if (key === "multiline") return regexp.multiline;
  if (key === "dotAll") return regexp.dotAll;
  if (key === "sticky") return regexp.sticky;
  if (key === "unicode") return regexp.unicode;
  if (key === "hasIndices") return Boolean(regexp.hasIndices);
  if (key === "unicodeSets") return Boolean(regexp.unicodeSets);
  if (key === "test") {
    return (text) => __tsp_regexp_exec_with_cursor(regexp, String(text), false).matched === true;
  }
  if (key === "exec") {
    return (text) => {
      const outcome = __tsp_regexp_exec_with_cursor(regexp, String(text), true);
      return outcome.miss ? undefined : outcome.value;
    };
  }
  if (key === "matchAll") {
    return (text) => {
      const source = String(text);
      if (!regexp.global) {
        return __tsp_wrap_iterator(source.matchAll(regexp), __tsp_regexp_match);
      }
      const raw = regexp.__tsp_last_index === undefined ? BigInt(regexp.lastIndex) : regexp.__tsp_last_index;
      const length = BigInt(source.length);
      const start = raw < 0n ? 0n : raw;
      if (start > length) {
        return {
          next() {
            return __tsp_iterator_result(false, undefined);
          },
          iterator() {
            return this;
          },
        };
      }
      const clone = new RegExp(regexp.source, regexp.flags);
      clone.lastIndex = Number(start);
      return __tsp_wrap_iterator(source.matchAll(clone), __tsp_regexp_match);
    };
  }
  return __tsp_bind(regexp, key);
}
