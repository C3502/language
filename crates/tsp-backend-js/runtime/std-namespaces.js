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
  SettleMode: Object.freeze({
    FailFast: __tsp_enum(__TSP_SETTLE_MODE_ENUM, 0),
    AllSettled: __tsp_enum(__TSP_SETTLE_MODE_ENUM, 1),
  }),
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
__tsp_register_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, "SettledResult", true, ["Fulfilled", "Rejected"]);
__tsp_register_enum(__TSP_SETTLE_MODE_ENUM, "SettleMode", false, ["FailFast", "AllSettled"]);
__tsp_promise_namespace.SettledResult = Object.freeze({
  Fulfilled: (value) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [value]),
  Rejected: (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason]),
});

(function installPromiseCombinators() {
  const nativeAll = __tsp_promise_namespace.all.bind(__tsp_promise_namespace);
  __tsp_promise_namespace.all = function all(values, mode) {
    if (mode === undefined || mode === null) return nativeAll(values);
    const modeValue = typeof mode === "bigint" ? mode : (mode && typeof mode === "object" ? mode.tag : 0);
    if (modeValue !== 1) return nativeAll(values);
    return Promise.all(Array.from(values, (value) =>
      Promise.resolve(value).then(
        (fulfilled) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 0, [fulfilled]),
        (reason) => __tsp_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, 1, [reason])
      )
    ));
  };
  if (typeof __tsp_promise_namespace.any !== "function") {
    __tsp_promise_namespace.any = function any(values) {
      return new Promise((resolve, reject) => {
        const items = Array.from(values);
        if (items.length === 0) {
          reject(new Error("AggregateError: all promises were rejected"));
          return;
        }
        let remaining = items.length;
        items.forEach((value) => Promise.resolve(value).then(resolve, () => {
          remaining -= 1;
          if (remaining === 0) reject(new Error("AggregateError: all promises were rejected"));
        }));
      });
    };
  }
})();

__tsp_register_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, "SettledResult", true, ["Fulfilled", "Rejected"]);
