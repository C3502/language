// ----- Primitive members -----

function __tsp_bigint_ordering(left, right) {
  const tag = left < right ? 0 : left > right ? 2 : 1;
  return __tsp_enum(__TSP_ORDERING_ENUM, tag);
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
      const tag = Number.isNaN(value) || Number.isNaN(other) ? 3 : value < other ? 0 : value > other ? 2 : 1;
      return __tsp_enum(__TSP_ORDERING_ENUM, tag);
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
      const tag = value < other ? 0 : value > other ? 2 : 1;
      return __tsp_enum(__TSP_ORDERING_ENUM, tag);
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
    return (separator, limit) => {
      let hostLimit;
      if (limit !== undefined && limit !== null) {
        const logicalLimit = __tsp_i64(limit);
        if (logicalLimit === 0n) return [];
        // Native treats negative limits as unlimited.  A positive limit above
        // Uint32Max is also effectively unlimited for any JS string, and must
        // not be passed through ToUint32 (which would wrap 2^32 to zero).
        hostLimit = logicalLimit < 0n || logicalLimit > 0xffffffffn
          ? undefined
          : Number(logicalLimit);
      }
      if (separator instanceof RegExp) {
        const clone = new RegExp(separator.source, separator.flags);
        clone.lastIndex = 0;
        return value.split(clone, hostLimit);
      }
      return value.split(separator, hostLimit);
    };
  }
  if (key === "match") {
    return (pattern) => {
      if (!(pattern instanceof RegExp)) {
        const result = value.match(pattern);
        return result === null ? undefined : __tsp_regexp_match(result);
      }
      const logical = __tsp_regexp_last_index(pattern);
      let result;
      if (pattern.global) {
        const clone = new RegExp(pattern.source, pattern.flags);
        clone.lastIndex = 0;
        result = value.match(clone);
        __tsp_regexp_set_last_index(pattern, 0n);
      } else if (pattern.sticky) {
        if (logical < 0n || logical > BigInt(value.length)) {
          __tsp_regexp_set_last_index(pattern, 0n);
          return undefined;
        }
        const clone = new RegExp(pattern.source, pattern.flags);
        clone.lastIndex = Number(logical);
        result = value.match(clone);
        __tsp_regexp_set_last_index(pattern, result === null ? 0n : BigInt(clone.lastIndex));
      } else {
        const clone = new RegExp(pattern.source, pattern.flags);
        clone.lastIndex = 0;
        result = value.match(clone);
      }
      return result === null ? undefined : __tsp_regexp_match(result);
    };
  }
  if (key === "matchAll") {
    return (pattern) => {
      if (pattern instanceof RegExp && !pattern.global) {
        __tsp_trap("String.matchAll expects a global RegExp");
      }
      if (pattern instanceof RegExp && pattern.global) {
        const logical = __tsp_regexp_last_index(pattern);
        const start = logical < 0n ? 0n : logical;
        if (start > BigInt(value.length)) {
          return {
            next() {
              return __tsp_iterator_result(false, undefined);
            },
            iterator() {
              return this;
            },
          };
        }
        const matcher = new RegExp(pattern.source, pattern.flags);
        matcher.lastIndex = Number(start);
        return __tsp_wrap_iterator(value.matchAll(matcher), __tsp_regexp_match);
      }
      return __tsp_wrap_iterator(value.matchAll(pattern), __tsp_regexp_match);
    };
  }
  if (key === "search") {
    return (pattern) => {
      if (!(pattern instanceof RegExp)) return BigInt(value.search(pattern));
      // String.search must preserve the TSP logical cursor and must never
      // expose the regexp's stale physical lastIndex to the host.
      const clone = new RegExp(pattern.source, pattern.flags);
      clone.lastIndex = 0;
      return BigInt(value.search(clone));
    };
  }
  if (key === "normalize") return (form) => value.normalize(form);
  if (key === "toString") return () => value;
  if (key === "replace" || key === "replaceAll") {
    return (search, replacement) => {
      if (!(search instanceof RegExp)) {
        if (typeof replacement !== "function") return value[key](search, replacement);
        const literalReplacer = (match, offset, input) =>
          replacement(match, BigInt(offset), input);
        return value[key](search, literalReplacer);
      }
      const global = search.global;
      const sticky = search.sticky;
      if (key === "replaceAll" && !global) {
        __tsp_trap("String.replaceAll expects a global RegExp");
      }
      if (global) {
        __tsp_regexp_set_last_index(search, 0n);
        search.lastIndex = 0;
      } else if (sticky) {
        const logical = __tsp_regexp_last_index(search);
        if (logical < 0n || logical > BigInt(value.length)) {
          __tsp_regexp_set_last_index(search, 0n);
          return value;
        }
        search.lastIndex = Number(logical);
      }
      let called = false;
      const replacer = typeof replacement !== "function" ? replacement : (...args) => {
        called = true;
        if (sticky && !global) __tsp_regexp_sync_last_index(search);
        const last = args.length - 1;
        const named = typeof args[last] === "object";
        if (named) args[last] = __tsp_regexp_groups(args[last], false);
        const offset = last - (named ? 2 : 1);
        args[offset] = BigInt(args[offset]);
        return replacement(...args);
      };
      try {
        return value[key](search, replacer);
      } finally {
        if (global) {
          __tsp_regexp_set_last_index(search, 0n);
        } else if (sticky && !called && key === "replace") {
          __tsp_regexp_sync_last_index(search);
        }
      }
    };
  }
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

