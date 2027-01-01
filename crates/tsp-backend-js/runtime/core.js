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

// Capability bags are lexical scopes, not replacements. A callee may receive
// a narrower bag that adds or overrides capabilities supplied by its body
// (for example a local `@Provide` in a higher-order handler), while
// capabilities already visible at the call site remain available to the
// callback. This mirrors the native runtime's nested capability scopes.
function __tsp_cap_with(bag) {
  if (bag === null || bag === undefined) return __tsp_cap_current;
  if (__tsp_cap_current === null) return bag;
  return Object.assign(Object.create(null), __tsp_cap_current, bag);
}

function __tsp_cap_invoke(bag, callee, thisArg, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return callee.apply(thisArg, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_method(bag, receiver, key, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_call_method(receiver, key, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_new(bag, Class, constructor, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_new(Class, constructor, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_new_value(bag, Class, args, targets) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_new_value(Class, args, targets);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_super_construct(bag, self, Derived, args, constructor) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_super_construct(self, Derived, args, constructor);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_super_method(bag, self, Derived, key, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_super_method(self, Derived, key, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

function __tsp_cap_call(bag, callee, args) {
  const previous = __tsp_cap_current;
  __tsp_cap_current = __tsp_cap_with(bag);
  try {
    return __tsp_call(callee, args);
  } finally {
    __tsp_cap_current = previous;
  }
}

// ---- Phase 4: algebraic-effect steppers ----
// A normal effectful function evaluates to a stepper (a raw generator marked
// with `__tsp_effect_stepper`). Effectful generators evaluate to an iterator
// whose `next` may return a pending descriptor instead of an IteratorResult.
function __tsp_effect_mark(stepper) {
  if (stepper && (typeof stepper === "object" || typeof stepper === "function")) {
    stepper.__tsp_effect_stepper = 1;
  }
  return stepper;
}
function __tsp_effect_return(value) {
  return { __tsp_effect_return: true, value: value };
}
// Non-local `break` / `continue` raised inside a synthetic effect stepper or
// handler driver. The marker propagates as an exception (running every
// intervening `finally` / `using` cleanup) until the try-effect boundary whose
// enclosing loop is the target converts it back into a real break/continue.
function __tsp_effect_jump(kind, target) {
  return { __tsp_effect_jump: kind, target: target };
}
function* __tsp_effect_delegate_value_sync(value) {
  if (value && value.__tsp_effect_pending === 1) {
    let current = value;
    let completed = false;
    try {
      while (current && current.__tsp_effect_pending === 1) {
        let resumed;
        let thrown = null;
        let didThrow = false;
        try {
          resumed = yield current.effect;
        } catch (error) {
          thrown = error;
          didThrow = true;
        }
        if (didThrow) {
          current = current.iterator.throw(thrown);
        } else {
          current = current.iterator.next(resumed);
        }
      }
      completed = true;
      return current;
    } finally {
      if (!completed && current && current.iterator && current.__tsp_effect_pending === 1) {
        try {
          current.iterator.return();
        } catch (_) {
          // Disposal failures surface through the normal iterator protocol.
        }
      }
    }
  }
  if (value && value.__tsp_effect_stepper === 1) return yield* value;
  return value;
}
async function* __tsp_effect_delegate_value_async(value) {
  value = await value;
  if (value && value.__tsp_effect_pending === 1) {
    let current = value;
    let completed = false;
    try {
      while (current && current.__tsp_effect_pending === 1) {
        let resumed;
        let thrown = null;
        let didThrow = false;
        try {
          resumed = yield current.effect;
        } catch (error) {
          thrown = error;
          didThrow = true;
        }
        if (didThrow) {
          current = await current.iterator.throw(thrown);
        } else {
          current = await current.iterator.next(resumed);
        }
      }
      completed = true;
      return current;
    } finally {
      if (!completed && current && current.iterator && current.__tsp_effect_pending === 1) {
        try {
          await current.iterator.return();
        } catch (_) {
          // Disposal failures surface through the normal iterator protocol.
        }
      }
    }
  }
  if (value && value.__tsp_effect_stepper === 1) return yield* value;
  return value;
}
function __tsp_effect_run(stepper, isAsync) {
  if (!stepper || stepper.__tsp_effect_stepper !== 1) return stepper;
  if (isAsync) {
    return (async () => {
      try {
        while (true) {
          const step = await stepper.next();
          if (step.done) return step.value;
          if (step.value && step.value.__tsp_effect) {
            __tsp_trap("unhandled effect " + step.value.op);
          }
          __tsp_trap("user yield escaped an effectful function");
        }
      } catch (error) {
        if (error && error.__tsp_effect_return) return error.value;
        if (error && error.__tsp_effect_jump) __tsp_trap("break/continue outside effect target");
        throw error;
      }
    })();
  }
  try {
    while (true) {
      const step = stepper.next();
      if (step.done) return step.value;
      if (step.value && step.value.__tsp_effect) {
        __tsp_trap("unhandled effect " + step.value.op);
      }
      __tsp_trap("user yield escaped an effectful function");
    }
  } catch (error) {
    if (error && error.__tsp_effect_return) return error.value;
    if (error && error.__tsp_effect_jump) __tsp_trap("break/continue outside effect target");
    throw error;
  }
}

// Eager collection combinators must step an effectful callback in the
// enclosing computation. These helpers are generators so they can delegate
// each callback without allocating a Promise in synchronous code.
function* __tsp_effect_hof_sync(method, receiver, args) {
  const callback = args[0];
  const length = receiver.length;
  const wantsAccumulator = method === "reduce" || method === "reduceRight";
  let result;
  let accumulator;
  let index;
  if (wantsAccumulator) {
    if (method === "reduce") {
      index = args.length > 1 ? 0 : 1;
      accumulator = args.length > 1 ? args[1] : receiver[0];
      if (args.length <= 1) result = receiver[0];
    } else {
      index = args.length > 1 ? length - 1 : length - 2;
      accumulator = args.length > 1 ? args[1] : receiver[length - 1];
      if (args.length <= 1) result = receiver[length - 1];
    }
    if (length === 0 && args.length <= 1) __tsp_trap("reduce of empty array without an initial value");
  } else {
    index = 0;
    if (method === "map" || method === "flatMap" || method === "filter") result = [];
    else if (method === "some") result = false;
    else if (method === "every") result = true;
    else result = undefined;
  }
  const step = method === "reduceRight" ? -1 : 1;
  while (wantsAccumulator ? (step > 0 ? index < length : index >= 0) : index < length) {
    const item = receiver[index];
    const callArgs = wantsAccumulator
      ? [accumulator, item, index, receiver]
      : [item, index, receiver];
    const value = yield* __tsp_effect_delegate_value_sync(__tsp_call(callback, callArgs));
    if (wantsAccumulator) {
      accumulator = value;
      result = value;
    } else if (method === "map") {
      result.push(value);
    } else if (method === "flatMap") {
      if (Array.isArray(value)) for (const element of value) result.push(element);
      else result.push(value);
    } else if (method === "filter") {
      if (value) result.push(item);
    } else if (method === "some") {
      if (value) { result = true; break; }
    } else if (method === "every") {
      if (!value) { result = false; break; }
    } else if (method === "find") {
      if (value) { result = item; break; }
    } else if (method === "findIndex") {
      if (value) { result = index; break; }
    }
    index += step;
  }
  return result;
}

async function* __tsp_effect_hof_async(method, receiver, args) {
  receiver = await receiver;
  const callback = args[0];
  const length = receiver.length;
  const wantsAccumulator = method === "reduce" || method === "reduceRight";
  let result;
  let accumulator;
  let index;
  if (wantsAccumulator) {
    if (method === "reduce") {
      index = args.length > 1 ? 0 : 1;
      accumulator = args.length > 1 ? args[1] : receiver[0];
      if (args.length <= 1) result = receiver[0];
    } else {
      index = args.length > 1 ? length - 1 : length - 2;
      accumulator = args.length > 1 ? args[1] : receiver[length - 1];
      if (args.length <= 1) result = receiver[length - 1];
    }
    if (length === 0 && args.length <= 1) __tsp_trap("reduce of empty array without an initial value");
  } else {
    index = 0;
    if (method === "map" || method === "flatMap" || method === "filter") result = [];
    else if (method === "some") result = false;
    else if (method === "every") result = true;
    else result = undefined;
  }
  const step = method === "reduceRight" ? -1 : 1;
  while (wantsAccumulator ? (step > 0 ? index < length : index >= 0) : index < length) {
    const item = receiver[index];
    const callArgs = wantsAccumulator
      ? [accumulator, item, index, receiver]
      : [item, index, receiver];
    const value = yield* __tsp_effect_delegate_value_async(__tsp_call(callback, callArgs));
    if (wantsAccumulator) {
      accumulator = value;
      result = value;
    } else if (method === "map") {
      result.push(value);
    } else if (method === "flatMap") {
      if (Array.isArray(value)) for (const element of value) result.push(element);
      else result.push(value);
    } else if (method === "filter") {
      if (value) result.push(item);
    } else if (method === "some") {
      if (value) { result = true; break; }
    } else if (method === "every") {
      if (!value) { result = false; break; }
    } else if (method === "find") {
      if (value) { result = item; break; }
    } else if (method === "findIndex") {
      if (value) { result = index; break; }
    }
    index += step;
  }
  return result;
}
