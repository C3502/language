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

