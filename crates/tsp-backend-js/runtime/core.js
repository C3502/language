// ===== TSP runtime =====
const __tsp_std = {};
const __TSP_I64_MIN = -9223372036854775808n;
const __TSP_I64_MAX = 9223372036854775807n;
const __TSP_ITERATOR_RESULT_ENUM = 4294967295;
const __TSP_JSON_VALUE_ENUM = 4294967294;
const __TSP_ORDERING_ENUM = 4294967293;
const __TSP_MONTH_ENUM = 4294967292;
const __TSP_WEEKDAY_ENUM = 4294967291;
const __TSP_BASE64_ALPHABET_ENUM = 4294967290;
const __TSP_TEXT_ENCODING_ENUM = 4294967289;
const __TSP_PROMISE_SETTLED_RESULT_ENUM = 4294967288;
const __TSP_SETTLE_MODE_ENUM = 4294967287;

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
  return typeof __tsp_enum_registry === "undefined" ? undefined : __tsp_enum_registry.get(id);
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
  if (__tsp_is_map(value)) {
    const entries = [...value.entries()].map(([key, item]) => `${__tsp_str(key)} => ${__tsp_str(item)}`);
    return `Map(${entries.join(", ")})`;
  }
  if (__tsp_is_set(value)) {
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

// Resource cleanup reports the latest failure and retains earlier failures as
// Error causes. Existing causes are preserved, and malformed non-Error causes
// are boxed so every generated link satisfies Error.cause's Optional<Error>
// contract in both the JS and native runtimes.
function __tsp_dispose_error(value) {
  return value instanceof Error ? value : new Error(__tsp_str(value));
}

function __tsp_dispose_chain(previous, next) {
  const older = __tsp_dispose_error(previous);
  const newer = __tsp_dispose_error(next);
  if (newer === older) return newer;

  const newerLinks = new Set([newer]);
  let cursor = newer;
  let tail;
  while (true) {
    const cause = cursor.cause;
    if (cause == undefined) {
      tail = cursor;
      break;
    }
    if (cause === older) return newer;
    if (!(cause instanceof Error)) {
      const boxed = new Error(__tsp_str(cause));
      cursor.cause = boxed;
      cursor = boxed;
    } else {
      if (newerLinks.has(cause)) return newer;
      newerLinks.add(cause);
      cursor = cause;
    }
  }

  // Appending to an existing cause chain must not introduce a cycle when an
  // application has already reused an Error object in its own cause links.
  const olderLinks = new Set();
  let probe = older;
  while (probe instanceof Error && !olderLinks.has(probe)) {
    if (newerLinks.has(probe)) return newer;
    olderLinks.add(probe);
    probe = probe.cause;
  }
  tail.cause = older;
  return newer;
}


function __tsp_is_map(value) {
  return value instanceof Map || (typeof __TspMap !== "undefined" && value instanceof __TspMap);
}

function __tsp_is_set(value) {
  return value instanceof Set || (typeof __TspSet !== "undefined" && value instanceof __TspSet);
}

// ----- Capability channel (@Inject / @Provide) -----
// Capability values travel in their own keyed bag, never in source arguments.
// Wrappers copy every slot they need into locals at entry, so the saved bag
// only has to live for the synchronous part of a call.
let __tsp_cap_current = null;

function __tsp_cap_get(key) {
  const bag = __tsp_cap_current;
  if (bag !== null && Object.prototype.hasOwnProperty.call(bag, key)) return bag[key];
  __tsp_trap(`missing injected capability: ${key}`);
}

function __tsp_cap_from(bag, key) {
  if (bag !== null && bag !== undefined && Object.prototype.hasOwnProperty.call(bag, key)) {
    return bag[key];
  }
  __tsp_trap(`missing injected capability: ${key}`);
}

function __tsp_cap_current_bag() {
  return __tsp_cap_current;
}

function __tsp_cap_invoke(bag, callee, thisArg, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return callee.apply(thisArg, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_method(bag, receiver, key, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_call_method(receiver, key, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_new(bag, Class, constructor, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_new(Class, constructor, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_new_value(bag, Class, args, targets) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_new_value(Class, args, targets);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_super_construct(bag, self, Derived, args, constructor) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_super_construct(self, Derived, args, constructor);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_super_method(bag, self, Derived, key, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_super_method(self, Derived, key, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_call(bag, callee, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = bag;
  try {
    return __tsp_call(callee, args);
  } finally {
    __tsp_cap_current = previous;
  }
}
