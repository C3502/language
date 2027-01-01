// ----- Enums and runtime types -----

const __tsp_enum_registry = new Map();
const __tsp_class_registry = new Map();

function __tsp_register_enum(id, name, tagged, variants) {
  __tsp_enum_registry.set(id, { name, tagged, variants });
}

function __tsp_register_class(id, constructor, name) {
  constructor.__tsp_class_name = name;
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
      if (desc.name === "Error") return value instanceof Error;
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


__tsp_register_enum(__TSP_ITERATOR_RESULT_ENUM, "IteratorResult", true, ["Yield", "Done"]);
__tsp_register_enum(__TSP_JSON_VALUE_ENUM, "JsonValue", true, ["Null", "Boolean", "Number", "String", "Array", "Object"]);
__tsp_register_enum(__TSP_ORDERING_ENUM, "Ordering", false, ["Less", "Equal", "Greater", "Unordered"]);
__tsp_register_enum(__TSP_MONTH_ENUM, "Month", false, ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]);
__tsp_register_enum(__TSP_WEEKDAY_ENUM, "Weekday", false, ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]);
__tsp_register_enum(__TSP_BASE64_ALPHABET_ENUM, "Alphabet", false, ["Standard", "UrlSafe"]);
__tsp_register_enum(__TSP_TEXT_ENCODING_ENUM, "TextEncoding", false, ["Utf8"]);
__tsp_register_enum(__TSP_PROMISE_SETTLED_RESULT_ENUM, "SettledResult", true, ["Fulfilled", "Rejected"]);
__tsp_register_enum(__TSP_SETTLE_MODE_ENUM, "SettleMode", false, ["FailFast", "AllSettled"]);

Object.assign(__tsp_std, {
  SettleMode: Object.freeze({
    FailFast: __tsp_enum(__TSP_SETTLE_MODE_ENUM, 0),
    AllSettled: __tsp_enum(__TSP_SETTLE_MODE_ENUM, 1),
  }),
  Ordering: Object.freeze({
    Less: __tsp_enum(__TSP_ORDERING_ENUM, 0),
    Equal: __tsp_enum(__TSP_ORDERING_ENUM, 1),
    Greater: __tsp_enum(__TSP_ORDERING_ENUM, 2),
    Unordered: __tsp_enum(__TSP_ORDERING_ENUM, 3),
  }),
});
