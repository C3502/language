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

// Runtime traps are branded privately so a source-level object with a
// lookalike `__tsp_trap` property can never bypass a user `catch` clause.
const __TSP_TRAPS = new WeakSet();

class __TspTrap extends Error {
  constructor(message) {
    super(String(message));
    this.name = "Trap";
    __TSP_TRAPS.add(this);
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
// Effect-protocol values are branded in module-private WeakMaps and WeakSets.
// User code can throw or yield objects with any property names it likes, but
// it cannot acquire membership in these brands, so a lookalike marker stays an
// ordinary user value and is never mistaken for internal control flow.
const __TSP_EFFECT_STEPPERS = new WeakSet();
const __TSP_EFFECT_REQUESTS = new WeakSet();
const __TSP_EFFECT_PENDING = new WeakMap();
const __TSP_EFFECT_CONTROLS = new WeakMap();

// A normal effectful function evaluates to a stepper (a raw generator marked
// here). Effectful generators evaluate to an iterator whose `next` may return
// a pending descriptor instead of an IteratorResult.
function __tsp_effect_mark(stepper) {
  if (stepper !== null && (typeof stepper === "object" || typeof stepper === "function")) {
    __TSP_EFFECT_STEPPERS.add(stepper);
  }
  return stepper;
}

function __tsp_effect_is_stepper(value) {
  return __TSP_EFFECT_STEPPERS.has(value);
}

// A pending operation yielded by a generated stepper. Only requests allocated
// here are recognized by the handler driver.
function __tsp_effect_request(effect, op, args) {
  const request = { effect: effect, op: op, args: args };
  __TSP_EFFECT_REQUESTS.add(request);
  return request;
}

function __tsp_effect_is_request(value) {
  return __TSP_EFFECT_REQUESTS.has(value);
}

// A suspended effectful generator handed to the enclosing stepper: the
// `effect` request was yielded by `iterator`, which resumes it. The payload is
// kept out of the marker object so even a leaked marker reveals nothing.
function __tsp_effect_pending(effect, iterator) {
  const pending = {};
  __TSP_EFFECT_PENDING.set(pending, { effect: effect, iterator: iterator });
  return pending;
}

function __tsp_effect_is_pending(value) {
  return __TSP_EFFECT_PENDING.has(value);
}

function __tsp_effect_pending_parts(value) {
  return __TSP_EFFECT_PENDING.get(value);
}

// Non-local `return` / `break` / `continue` markers propagated as exceptions.
// `kind` is "return" (value is the result) or "jump" (value is the keyword and
// target is the loop id). They run every intervening `finally` / `using`
// cleanup until the try-effect boundary that owns them converts them back.
function __tsp_effect_return(value) {
  const marker = {};
  __TSP_EFFECT_CONTROLS.set(marker, { kind: "return", value: value, target: 0 });
  return marker;
}

function __tsp_effect_jump(kind, target) {
  const marker = {};
  __TSP_EFFECT_CONTROLS.set(marker, { kind: "jump", value: kind, target: target });
  return marker;
}

function __tsp_effect_control(value) {
  return __TSP_EFFECT_CONTROLS.get(value);
}

function __tsp_effect_jump_info(value) {
  const control = __TSP_EFFECT_CONTROLS.get(value);
  return control !== undefined && control.kind === "jump" ? control : undefined;
}

// Internal throws bypass user `catch` clauses: traps abort the program and
// effect-control markers belong to the enclosing effect protocol only.
function __tsp_is_internal_throw(value) {
  return __TSP_TRAPS.has(value) || __TSP_EFFECT_CONTROLS.has(value);
}

function* __tsp_effect_delegate_value_sync(value) {
  if (__tsp_effect_is_pending(value)) {
    let current = value;
    let completed = false;
    try {
      while (__tsp_effect_is_pending(current)) {
        const pending = __tsp_effect_pending_parts(current);
        let resumed;
        let thrown = null;
        let didThrow = false;
        try {
          resumed = yield pending.effect;
        } catch (error) {
          thrown = error;
          didThrow = true;
        }
        if (didThrow) {
          current = pending.iterator.throw(thrown);
        } else {
          current = pending.iterator.next(resumed);
        }
      }
      completed = true;
      return current;
    } finally {
      if (!completed && __tsp_effect_is_pending(current)) {
        try {
          __tsp_effect_pending_parts(current).iterator.return();
        } catch (_) {
          // Disposal failures surface through the normal iterator protocol.
        }
      }
    }
  }
  if (__tsp_effect_is_stepper(value)) return yield* value;
  return value;
}

async function* __tsp_effect_delegate_value_async(value) {
  value = await value;
  if (__tsp_effect_is_pending(value)) {
    let current = value;
    let completed = false;
    try {
      while (__tsp_effect_is_pending(current)) {
        const pending = __tsp_effect_pending_parts(current);
        let resumed;
        let thrown = null;
        let didThrow = false;
        try {
          resumed = yield pending.effect;
        } catch (error) {
          thrown = error;
          didThrow = true;
        }
        if (didThrow) {
          current = await pending.iterator.throw(thrown);
        } else {
          current = await pending.iterator.next(resumed);
        }
      }
      completed = true;
      return current;
    } finally {
      if (!completed && __tsp_effect_is_pending(current)) {
        try {
          await __tsp_effect_pending_parts(current).iterator.return();
        } catch (_) {
          // Disposal failures surface through the normal iterator protocol.
        }
      }
    }
  }
  if (__tsp_effect_is_stepper(value)) return yield* value;
  return value;
}

function __tsp_effect_run(stepper, isAsync) {
  if (!__tsp_effect_is_stepper(stepper)) return stepper;
  if (isAsync === undefined) {
    isAsync = typeof stepper[Symbol.asyncIterator] === "function";
  }
  if (isAsync) {
    return (async () => {
      try {
        while (true) {
          const step = await stepper.next();
          if (step.done) return step.value;
          if (__tsp_effect_is_request(step.value)) {
            __tsp_trap("unhandled effect " + step.value.op);
          }
          __tsp_trap("user yield escaped an effectful function");
        }
      } catch (error) {
        const control = __tsp_effect_control(error);
        if (control !== undefined) {
          if (control.kind === "return") return control.value;
          __tsp_trap("break/continue outside effect target");
        }
        throw error;
      }
    })();
  }
  try {
    while (true) {
      const step = stepper.next();
      if (step.done) return step.value;
      if (__tsp_effect_is_request(step.value)) {
        __tsp_trap("unhandled effect " + step.value.op);
      }
      __tsp_trap("user yield escaped an effectful function");
    }
  } catch (error) {
    const control = __tsp_effect_control(error);
    if (control !== undefined) {
      if (control.kind === "return") return control.value;
      __tsp_trap("break/continue outside effect target");
    }
    throw error;
  }
}

// Eager collection combinators must step an effectful callback in the
// enclosing computation. The iteration state machine is shared between the
// sync and async delegates; only the delegation primitive differs.
function __tsp_effect_hof_state(method, receiver, args) {
  const length = receiver.length;
  const wantsAccumulator = method === "reduce" || method === "reduceRight";
  const state = {
    method: method,
    receiver: receiver,
    callback: args[0],
    wantsAccumulator: wantsAccumulator,
    length: length,
    index: 0,
    step: method === "reduceRight" ? -1 : 1,
    accumulator: undefined,
    result: undefined,
    done: false,
  };
  if (wantsAccumulator) {
    if (method === "reduce") {
      state.index = args.length > 1 ? 0 : 1;
      state.accumulator = args.length > 1 ? args[1] : receiver[0];
      if (args.length <= 1) state.result = receiver[0];
    } else {
      state.index = args.length > 1 ? length - 1 : length - 2;
      state.accumulator = args.length > 1 ? args[1] : receiver[length - 1];
      if (args.length <= 1) state.result = receiver[length - 1];
    }
    if (length === 0 && args.length <= 1) {
      __tsp_trap("reduce of empty array without an initial value");
    }
  } else if (method === "map" || method === "flatMap" || method === "filter") {
    state.result = [];
  } else if (method === "some") {
    state.result = false;
  } else if (method === "every") {
    state.result = true;
  }
  return state;
}

function __tsp_effect_hof_has_next(state) {
  if (state.done) return false;
  if (state.wantsAccumulator) {
    return state.step > 0 ? state.index < state.length : state.index >= 0;
  }
  return state.index < state.length;
}

function __tsp_effect_hof_args(state) {
  const item = state.receiver[state.index];
  return state.wantsAccumulator
    ? [state.accumulator, item, state.index, state.receiver]
    : [item, state.index, state.receiver];
}

function __tsp_effect_hof_apply(state, value) {
  const method = state.method;
  if (state.wantsAccumulator) {
    state.accumulator = value;
    state.result = value;
    return;
  }
  if (method === "map") {
    state.result.push(value);
  } else if (method === "flatMap") {
    if (Array.isArray(value)) for (const element of value) state.result.push(element);
    else state.result.push(value);
  } else if (method === "filter") {
    if (value) state.result.push(state.receiver[state.index]);
  } else if (method === "some") {
    if (value) {
      state.result = true;
      state.done = true;
    }
  } else if (method === "every") {
    if (!value) {
      state.result = false;
      state.done = true;
    }
  } else if (method === "find") {
    if (value) {
      state.result = state.receiver[state.index];
      state.done = true;
    }
  } else if (method === "findIndex") {
    if (value) {
      state.result = state.index;
      state.done = true;
    }
  }
}

function* __tsp_effect_hof_sync(method, receiver, args) {
  const state = __tsp_effect_hof_state(method, receiver, args);
  while (__tsp_effect_hof_has_next(state)) {
    const value = yield* __tsp_effect_delegate_value_sync(
      __tsp_call(state.callback, __tsp_effect_hof_args(state))
    );
    __tsp_effect_hof_apply(state, value);
    state.index += state.step;
  }
  return state.result;
}

async function* __tsp_effect_hof_async(method, receiver, args) {
  const state = __tsp_effect_hof_state(method, await receiver, args);
  while (__tsp_effect_hof_has_next(state)) {
    const value = yield* __tsp_effect_delegate_value_async(
      __tsp_call(state.callback, __tsp_effect_hof_args(state))
    );
    __tsp_effect_hof_apply(state, value);
    state.index += state.step;
  }
  return state.result;
}
