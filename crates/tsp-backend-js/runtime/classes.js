// ----- Classes and construction -----

function __tsp_select_constructor(Class, args) {
  const constructors = Class.__tsp_ctors;
  if (!constructors || constructors.length === 0) return null;
  for (const constructor of constructors) {
    const minimum = constructor.__tsp_min_args ?? 0;
    const maximum = constructor.__tsp_max_args ?? Infinity;
    if (args.length >= minimum && args.length <= maximum) return constructor;
  }
  __tsp_trap(`no matching constructor for ${Class?.name ?? "class"} with ${args.length} argument(s)`);
}

function __tsp_init_fields(Class, self) {
  let done = __tsp_field_state.get(self);
  if (!done) {
    done = new Set();
    __tsp_field_state.set(self, done);
  }
  if (done.has(Class)) return;
  done.add(Class);
  if (
    Object.prototype.hasOwnProperty.call(Class, "__tsp_init_fields") &&
    typeof Class.__tsp_init_fields === "function"
  ) {
    Class.__tsp_init_fields.call(self);
  }
}

// Initializes `self` for a class that extends the built-in `Error`. Mirrors the
// native runtime's `tsp_error_init`: `name` defaults to the concrete subclass
// name, `message` to the first argument, optional `cause` to the second.
function __tsp_init_error(Class, self, args) {
  const name = Class.__tsp_class_name ?? Class.name ?? "Error";
  const message = args.length === 0 || args[0] === undefined ? "" : __tsp_str(args[0]);
  self.name = name;
  self.message = message;
  if (args.length > 1) self.cause = args[1];
  self.stack = message === "" ? name : `${name}: ${message}`;
}

function __tsp_construct_base(Class, self, args) {
  const Base = Object.getPrototypeOf(Class);
  if (Base === __tsp_std.Error) {
    __tsp_init_error(Class, self, args);
    return;
  }
  if (!Base || Base.__tsp_is_class !== true) return;
  const constructor = __tsp_select_constructor(Base, args);
  if (constructor) {
    __tsp_invoke_constructor(Base, self, constructor, args);
    return;
  }
  __tsp_construct_base(Base, self, args);
  __tsp_init_fields(Base, self);
}

function __tsp_invoke_constructor(Class, self, constructor, args) {
  if (constructor.__tsp_calls_super !== true) {
    __tsp_construct_base(Class, self, args);
    __tsp_init_fields(Class, self);
  }
  constructor.apply(self, args);
}

function __tsp_new(Class, constructor, args) {
  if (typeof Class !== "function") __tsp_trap("value is not constructible");
  const self = Object.create(Class.prototype);
  const selected = constructor ?? __tsp_select_constructor(Class, args);
  if (selected) {
    __tsp_invoke_constructor(Class, self, selected, args);
    return self;
  }
  __tsp_construct_base(Class, self, args);
  __tsp_init_fields(Class, self);
  return self;
}

function __tsp_new_value(Class, args, targets) {
  if (typeof Class !== "function" || Class.__tsp_is_class !== true) {
    __tsp_trap("value is not constructible");
  }
  for (const [id, constructor] of targets) {
    if (__tsp_class_registry.get(id) === Class) {
      return __tsp_new(Class, constructor, constructor === null ? [] : args);
    }
  }
  __tsp_trap("no matching constructor for class value");
}

function __tsp_super_construct(self, DerivedClass, args, selected = null) {
  const Base = Object.getPrototypeOf(DerivedClass);
  if (Base === __tsp_std.Error) {
    __tsp_init_error(DerivedClass, self, args);
  } else if (Base && Base.__tsp_is_class === true) {
    const constructor = selected ?? __tsp_select_constructor(Base, args);
    if (constructor) {
      __tsp_invoke_constructor(Base, self, constructor, args);
    } else {
      __tsp_construct_base(Base, self, args);
      __tsp_init_fields(Base, self);
    }
  }
  __tsp_init_fields(DerivedClass, self);
}

function __tsp_super_holder(self, DerivedClass) {
  const Base = Object.getPrototypeOf(DerivedClass);
  if (!Base) return null;
  return typeof self === "function" ? Base : Base.prototype;
}

function __tsp_super_set(self, DerivedClass, key, value) {
  const holder = __tsp_super_holder(self, DerivedClass);
  if (!holder) __tsp_trap(`member "${String(key)}" not found on super`);
  let cursor = holder;
  while (cursor !== null) {
    if (Object.prototype.hasOwnProperty.call(cursor, "set_" + String(key))) {
      const setter = cursor["set_" + String(key)];
      if (typeof setter === "function") {
        setter.call(self, value);
        return value;
      }
      break;
    }
    cursor = Object.getPrototypeOf(cursor);
  }
  cursor = holder;
  while (cursor !== null) {
    const descriptor = Object.getOwnPropertyDescriptor(cursor, key);
    if (descriptor) {
      if (typeof descriptor.set === "function") {
        descriptor.set.call(self, value);
        return value;
      }
      break;
    }
    cursor = Object.getPrototypeOf(cursor);
  }
  __tsp_member_set(self, key, value);
  return value;
}

function __tsp_super_method(self, DerivedClass, key, args) {
  const holder = __tsp_super_holder(self, DerivedClass);
  if (!holder) __tsp_trap(`member "${String(key)}" not found on super`);
  const getter = holder["get_" + String(key)];
  const method = typeof getter === "function" ? getter.call(self) : holder[key];
  if (typeof method !== "function") __tsp_trap(`super member "${String(key)}" is not a method`);
  return method.apply(self, args);
}

function __tsp_super_get(self, DerivedClass, key) {
  const holder = __tsp_super_holder(self, DerivedClass);
  if (!holder) __tsp_trap(`member "${String(key)}" not found on super`);
  let cursor = holder;
  while (cursor !== null) {
    if (Object.prototype.hasOwnProperty.call(cursor, "get_" + String(key))) {
      const getter = cursor["get_" + String(key)];
      if (typeof getter === "function") return getter.call(self);
      break;
    }
    cursor = Object.getPrototypeOf(cursor);
  }
  cursor = holder;
  while (cursor !== null) {
    const descriptor = Object.getOwnPropertyDescriptor(cursor, key);
    if (descriptor) {
      if (typeof descriptor.get === "function") return descriptor.get.call(self);
      const member = descriptor.value;
      if (typeof member === "function") return member.bind(self);
      return __tsp_member_get(self, key);
    }
    cursor = Object.getPrototypeOf(cursor);
  }
  return __tsp_member_get(self, key);
}
