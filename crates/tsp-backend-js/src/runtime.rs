//! Lazily emitted, shadow-safe runtime helpers for the JavaScript backend.
//!
//! Each helper owns a base name that is suffixed until it collides with no
//! identifier in the user syntax tree. Helpers are only emitted when the
//! emitter actually requests them, and helper dependencies are pulled in
//! transitively.

use std::collections::{BTreeMap, BTreeSet};

pub(crate) const TRAP_CLASS: &str = "trap_class";
pub(crate) const TRAP: &str = "trap";
pub(crate) const IS_TRAP: &str = "is_trap";
pub(crate) const SAME_ZERO: &str = "same_zero";
pub(crate) const GLOBAL: &str = "global";
pub(crate) const IFACES: &str = "ifaces";
pub(crate) const IFACE_HAS: &str = "iface_has";
pub(crate) const IFACE: &str = "iface";
pub(crate) const TARGS_SYM: &str = "targs_sym";
pub(crate) const TARGS_STACK: &str = "targs_stack";
pub(crate) const WITH_TARGS: &str = "with_targs";
pub(crate) const GET_TARGS: &str = "get_targs";
pub(crate) const ORDERING: &str = "ordering";
pub(crate) const DESC: &str = "desc";
pub(crate) const INT: &str = "int";
pub(crate) const BINOP: &str = "binop";
pub(crate) const UNOP: &str = "unop";
pub(crate) const INDEX_GET: &str = "index_get";
pub(crate) const INDEX_SET: &str = "index_set";
pub(crate) const BIND_METHOD: &str = "bind_method";
pub(crate) const VARIANT: &str = "variant";
pub(crate) const ITERATOR_RESULT: &str = "iterator_result";
pub(crate) const GEN: &str = "gen";
pub(crate) const ASYNC_GEN: &str = "async_gen";
pub(crate) const ITER: &str = "iter";
pub(crate) const ASYNC_ITER: &str = "async_iter";
pub(crate) const DISPOSE: &str = "dispose";
pub(crate) const DISPOSE_AWAIT: &str = "dispose_await";
pub(crate) const CAST: &str = "cast";
pub(crate) const STD: &str = "std";

const ORDER: &[(&str, &str)] = &[
    (GLOBAL, "__tsp_global"),
    (TRAP_CLASS, "__tsp_Trap"),
    (TRAP, "__tsp_trap"),
    (IS_TRAP, "__tsp_is_trap"),
    (SAME_ZERO, "__tsp_same_zero"),
    (IFACES, "__tsp_ifaces"),
    (IFACE_HAS, "__tsp_iface_has"),
    (IFACE, "__tsp_iface"),
    (TARGS_SYM, "__tsp_targs_sym"),
    (TARGS_STACK, "__tsp_targ_stack"),
    (WITH_TARGS, "__tsp_with_targs"),
    (GET_TARGS, "__tsp_get_targs"),
    (ORDERING, "__tsp_Ordering"),
    (DESC, "__tsp_desc"),
    (INT, "__tsp_int"),
    (BINOP, "__tsp_binop"),
    (UNOP, "__tsp_unop"),
    (INDEX_GET, "__tsp_index_get"),
    (INDEX_SET, "__tsp_index_set"),
    (BIND_METHOD, "__tsp_bind_method"),
    (VARIANT, "__tsp_variant"),
    (ITERATOR_RESULT, "__tsp_iterator_result"),
    (GEN, "__tsp_gen"),
    (ASYNC_GEN, "__tsp_async_gen"),
    (ITER, "__tsp_iter"),
    (ASYNC_ITER, "__tsp_async_iter"),
    (DISPOSE, "__tsp_dispose"),
    (DISPOSE_AWAIT, "__tsp_dispose_await"),
    (CAST, "__tsp_cast"),
    (STD, "__tsp_std"),
];

fn dependencies(key: &str) -> &'static [&'static str] {
    match key {
        TRAP_CLASS => &[GLOBAL],
        TRAP | IS_TRAP => &[TRAP_CLASS],
        IFACE => &[GLOBAL, IFACES, IFACE_HAS],
        ORDERING => &[GLOBAL],
        INT => &[GLOBAL, TRAP],
        WITH_TARGS | GET_TARGS => &[TARGS_STACK],
        DESC => &[GLOBAL, IFACES, IFACE_HAS, TARGS_SYM, GET_TARGS],
        BINOP => &[TRAP, IFACE_HAS, INT],
        UNOP => &[TRAP, IFACE_HAS, INT],
        INDEX_GET => &[TRAP, IFACE_HAS, GLOBAL],
        INDEX_SET => &[TRAP, IFACE_HAS],
        BIND_METHOD => &[GLOBAL],
        VARIANT => &[TRAP, GLOBAL],
        ITERATOR_RESULT => &[VARIANT, GLOBAL],
        GEN | ASYNC_GEN => &[ITERATOR_RESULT],
        ITER => &[TRAP, GLOBAL],
        ASYNC_ITER => &[TRAP, GLOBAL],
        DISPOSE | DISPOSE_AWAIT | CAST => &[TRAP],
        STD => &[
            GLOBAL,
            IFACES,
            VARIANT,
            ITERATOR_RESULT,
            ITER,
            TRAP,
            INT,
            ORDERING,
        ],
        _ => &[],
    }
}

#[derive(Debug)]
pub(crate) struct Runtime {
    names: BTreeMap<&'static str, String>,
    used: BTreeSet<&'static str>,
}

impl Runtime {
    pub(crate) fn new(user_names: &BTreeSet<String>) -> Self {
        let mut taken: BTreeSet<String> = user_names.iter().cloned().collect();
        let mut names = BTreeMap::new();
        for (key, base) in ORDER {
            let mut candidate = (*base).to_owned();
            let mut suffix = 1usize;
            while taken.contains(&candidate) {
                candidate = format!("{base}_{suffix}");
                suffix += 1;
            }
            taken.insert(candidate.clone());
            names.insert(*key, candidate);
        }
        Self {
            names,
            used: BTreeSet::new(),
        }
    }

    pub(crate) fn name(&self, key: &str) -> &str {
        &self.names[key]
    }

    pub(crate) fn allocated_names(&self) -> impl Iterator<Item = &String> {
        self.names.values()
    }

    pub(crate) fn need(&mut self, key: &'static str) -> String {
        self.mark(key);
        self.name(key).to_owned()
    }

    fn mark(&mut self, key: &'static str) {
        if !self.used.insert(key) {
            return;
        }
        for dependency in dependencies(key) {
            self.mark(dependency);
        }
    }

    pub(crate) fn render(&self) -> String {
        if self.used.is_empty() {
            return String::new();
        }
        let mut rendered = String::new();
        for (key, _) in ORDER {
            if !self.used.contains(key) {
                continue;
            }
            let snippet = match *key {
                TRAP_CLASS => {
                    r#"class %trap_class% extends %global%.Error {
  constructor(message) {
    super(message);
    this.name = "Trap";
  }
}"#
                }
                TRAP => {
                    r#"function %trap%(message) {
  throw new %trap_class%("" + message);
}"#
                }
                IS_TRAP => {
                    r#"function %is_trap%(error) {
  return error instanceof %trap_class%;
}"#
                }
                SAME_ZERO => {
                    r#"function %same_zero%(left, right) {
  return left === right || (left !== left && right !== right);
}"#
                }
                GLOBAL => r#"const %global% = globalThis;"#,
                IFACES => r#"const %ifaces% = %global%.Symbol("tsp.ifaces");"#,
                IFACE_HAS => {
                    r#"function %iface_has%(object, name) {
  if (object === null || object === undefined) return false;
  const kind = typeof object;
  if (kind !== "object" && kind !== "function") return false;
  const tags = object[%ifaces%];
  return tags !== undefined && tags.has(name);
}"#
                }
                IFACE => {
                    r#"function %iface%(name) {
  const tag = function () {};
  tag.__tsp_iface = name;
  %global%.Object.defineProperty(tag, %global%.Symbol.hasInstance, {
    value: function (value) {
      return %iface_has%(value, name);
    },
  });
  return tag;
}"#
                }
                TARGS_SYM => r#"const %targs_sym% = %global%.Symbol("tsp.targs");"#,
                TARGS_STACK => r#"let %targs_stack% = [];"#,
                WITH_TARGS => {
                    r#"function %with_targs%(kind, args, thunk) {
  %targs_stack%.push({ kind, args });
  try {
    return thunk();
  } finally {
    %targs_stack%.pop();
  }
}"#
                }
                GET_TARGS => {
                    r#"function %get_targs%(kind) {
  const top = %targs_stack%[%targs_stack%.length - 1];
  if (top !== undefined && top.kind === kind) return top.args;
  return void 0;
}"#
                }
                ORDERING => {
                    r#"const %ordering% = %global%.Object.freeze({ Less: 0, Equal: 1, Greater: 2, Unordered: 3 });"#
                }
                INT => {
                    r#"const %int% = (() => {
  const MIN = -(1n << 63n);
  const MAX = (1n << 63n) - 1n;
  const WIDTH = 1n << 64n;
  const MASK = WIDTH - 1n;
  const checked = (value, message) => {
    if (value < MIN || value > MAX) %trap%(message);
    return value;
  };
  const normalize = (value) => {
    let result = value & MASK;
    if (result >= (1n << 63n)) result -= WIDTH;
    return result;
  };
  const shift = (value) => Number(value & 63n);
  const binary = (op, left, right) => {
    if (typeof right !== "bigint") %trap%("integer operation requires an Int operand");
    switch (op) {
      case "+": return checked(left + right, "integer overflow");
      case "-": return checked(left - right, "integer overflow");
      case "*": return checked(left * right, "integer overflow");
      case "/":
        if (right === 0n) %trap%("division by zero");
        if (left === MIN && right === -1n) %trap%("integer overflow");
        return left / right;
      case "%":
        if (right === 0n) %trap%("remainder by zero");
        if (left === MIN && right === -1n) %trap%("integer overflow");
        return left % right;
      case "**":
        if (right < 0n) %trap%("negative integer exponent");
        return checked(left ** right, "integer overflow");
      case "&": return normalize(left & right);
      case "|": return normalize(left | right);
      case "^": return normalize(left ^ right);
      case "<<": return normalize(left << BigInt(shift(right)));
      case ">>": return left >> BigInt(shift(right));
      case ">>>": {
        const unsigned = left < 0n ? left + WIDTH : left;
        return normalize(unsigned >> BigInt(shift(right)));
      }
      case "==":
      case "===": return left === right;
      case "!=":
      case "!==": return left !== right;
      case "<": return left < right;
      case "<=": return left <= right;
      case ">": return left > right;
      case ">=": return left >= right;
      default: return void 0;
    }
  };
  return {
    MIN,
    MAX,
    WIDTH,
    checked,
    normalize,
    binary,
    negate(value) {
      if (value === MIN) %trap%("integer overflow");
      return -value;
    },
    update(value, delta) {
      return checked(value + delta, "integer overflow");
    },
    convert(value, min, max, name) {
      if (value < min || value > max) %trap%("integer conversion out of range: " + name);
      return value;
    },
  };
})();"#
                }
                DESC => {
                    r#"function %desc_prim_d%(name) { return { kind: "prim", name }; }
function %desc_class_d%(ctor, name, args) { return { kind: "class", ctor, name, args: args || [] }; }
function %desc_iface_d%(id, args) { return { kind: "iface", id, args: args || [] }; }
function %desc_union_d%(members) { return { kind: "union", members }; }
function %desc_inter_d%(members) { return { kind: "intersection", members }; }
function %desc_array_d%(element) { return { kind: "array", element }; }
function %desc_tuple_d%(elements) { return { kind: "tuple", elements }; }
function %desc_literal_d%(value) { return { kind: "literal", value }; }
function %desc_enum_d%(tag) { return { kind: "enum", tag }; }
function %desc_any_d%() { return { kind: "any" }; }
function %same_desc_d%(a, b) {
  if (a === b) return true;
  if (!a || !b) return false;
  if (a.kind === "any" || b.kind === "any") return true;
  if (a.kind === "union") return a.members.every((m) => %same_desc_d%(m, b));
  if (b.kind === "union") return b.members.some((m) => %same_desc_d%(a, m));
  if (a.kind !== b.kind) return false;
  switch (a.kind) {
    case "prim": return a.name === b.name;
    case "literal": return a.value === b.value || (a.value !== a.value && b.value !== b.value);
    case "class": {
      if (a.ctor !== b.ctor) return false;
      const left = a.args || [];
      const right = b.args || [];
      if (left.length !== right.length) return false;
      for (let i = 0; i < left.length; i += 1) if (!%same_desc_d%(left[i], right[i])) return false;
      return true;
    }
    case "iface": {
      if (a.id !== b.id) return false;
      const left = a.args || [];
      const right = b.args || [];
      if (right.length === 0) return true;
      if (left.length !== right.length) return false;
      for (let i = 0; i < left.length; i += 1) if (!%same_desc_d%(left[i], right[i])) return false;
      return true;
    }
    case "union":
      return a.members.length === b.members.length && a.members.every((m, i) => %same_desc_d%(m, b.members[i]));
    case "intersection":
      return a.members.length === b.members.length && a.members.every((m, i) => %same_desc_d%(m, b.members[i]));
    case "array":
      return %same_desc_d%(a.element, b.element);
    case "tuple":
      return a.elements.length === b.elements.length && a.elements.every((m, i) => %same_desc_d%(m, b.elements[i]));
    case "enum": return a.tag === b.tag;
  }
  return false;
}
function %instanceof_class_d%(value, ctor, expected) {
  if (value === null || value === undefined) return false;
  let ok = false;
  try { ok = value instanceof ctor; } catch (error) { ok = false; }
  if (!ok) return false;
  if (!expected || expected.length === 0) return true;
  const actual = value[%targs_sym%];
  if (!actual || actual.length !== expected.length) return false;
  for (let i = 0; i < expected.length; i += 1) if (!%same_desc_d%(actual[i], expected[i])) return false;
  return true;
}
function %instanceof_desc_d%(value, desc) {
  if (!desc) return false;
  switch (desc.kind) {
    case "any": return true;
    case "prim": {
      switch (desc.name) {
        case "Int": return typeof value === "bigint" && value >= -(1n << 63n) && value <= (1n << 63n) - 1n;
        case "Float": return typeof value === "number";
        case "Float.Float32": return typeof value === "number";
        case "Int.Int8": return typeof value === "bigint" && value >= -128n && value <= 127n;
        case "Int.Int16": return typeof value === "bigint" && value >= -32768n && value <= 32767n;
        case "Int.Int32": return typeof value === "bigint" && value >= -(1n << 31n) && value <= (1n << 31n) - 1n;
        case "Int.UInt8": return typeof value === "bigint" && value >= 0n && value <= 255n;
        case "Int.UInt16": return typeof value === "bigint" && value >= 0n && value <= 65535n;
        case "Int.UInt32": return typeof value === "bigint" && value >= 0n && value <= (1n << 32n) - 1n;
        case "Int.UInt64": return typeof value === "bigint" && value >= 0n && value <= (1n << 64n) - 1n;
        case "String": return typeof value === "string";
        case "Boolean": return typeof value === "boolean";
        case "Symbol": return typeof value === "symbol";
        case "Undefined": return value === void 0;
        case "Null": return value === null;
        case "Object": return value !== null && (typeof value === "object" || typeof value === "function");
        case "Function": return typeof value === "function";
        case "Never": return false;
        default: return true;
      }
    }
    case "literal": return value === desc.value || (value !== value && desc.value !== desc.value);
    case "class": return %instanceof_class_d%(value, desc.ctor, desc.args);
    case "iface": return %iface_has%(value, desc.id);
    case "union": return desc.members.some((m) => %instanceof_desc_d%(value, m));
    case "intersection": return desc.members.every((m) => %instanceof_desc_d%(value, m));
    case "array": return %global%.Array.isArray(value) && value.every((item) => %instanceof_desc_d%(item, desc.element));
    case "tuple": {
      if (!%global%.Array.isArray(value)) return false;
      if (value.length !== desc.elements.length) return false;
      return desc.elements.every((m, i) => %instanceof_desc_d%(value[i], m));
    }
    case "enum": return value !== null && value !== undefined && value.__tsp_tag_name === desc.tag;
  }
  return false;
}
function %current_fn_targ_d%(index) {
  const args = %get_targs%("fn");
  if (!args || index >= args.length) return %desc_any_d%();
  return args[index] || %desc_any_d%();
}"#
                }
                BINOP => {
                    r#"function %binop%(op, left, right) {
  const invoke = (iface, method) => {
    if (left === null || left === undefined) return null;
    const kind = typeof left;
    if (kind !== "object" && kind !== "function") return null;
    if (%iface_has%(left, iface) && typeof left[method] === "function") return left[method].bind(left);
    return null;
  };
  if (typeof left === "bigint") {
    if (op === "+" && typeof right === "string") return String(left) + right;
    return %int%.binary(op, left, right);
  }
  switch (op) {
    case "+": {
      const f = invoke("Addition", "add");
      if (f) return f(right);
      const concat = invoke("Concatenable", "concat");
      if (concat) return concat(right);
      if (typeof left === "string" || typeof right === "string") return String(left) + String(right);
      return left + right;
    }
    case "-": {
      const f = invoke("Subtraction", "subtract");
      if (f) return f(right);
      return left - right;
    }
    case "*": {
      const f = invoke("Multiplication", "multiply");
      if (f) return f(right);
      return left * right;
    }
    case "/": {
      const f = invoke("Division", "divide");
      if (f) return f(right);
      return left / right;
    }
    case "%": {
      const f = invoke("Remainder", "remainder");
      if (f) return f(right);
      return left % right;
    }
    case "**": {
      const f = invoke("Exponentiation", "exponentiate");
      if (f) return f(right);
      return left ** right;
    }
    case "&": {
      const f = invoke("BitwiseAnd", "bitwiseAnd");
      if (f) return f(right);
      return left & right;
    }
    case "|": {
      const f = invoke("BitwiseOr", "bitwiseOr");
      if (f) return f(right);
      return left | right;
    }
    case "^": {
      const f = invoke("BitwiseXor", "bitwiseXor");
      if (f) return f(right);
      return left ^ right;
    }
    case "<<": {
      const f = invoke("LeftShift", "leftShift");
      if (f) return f(right);
      return left << right;
    }
    case ">>": {
      const f = invoke("RightShift", "rightShift");
      if (f) return f(right);
      return left >> right;
    }
    case ">>>": {
      const f = invoke("UnsignedRightShift", "unsignedRightShift");
      if (f) return f(right);
      return left >>> right;
    }
    case "==":
    case "===": {
      const f = invoke("Equatable", "equals");
      if (f) return !!f(right);
      return left === right;
    }
    case "!=":
    case "!==": {
      const f = invoke("Equatable", "equals");
      if (f) return !f(right);
      return left !== right;
    }
    case "<":
    case "<=":
    case ">":
    case ">=": {
      const f = invoke("Comparable", "compareTo");
      if (f) {
        const order = f(right);
        if (order === 3) return false;
        if (order === 0) return op === "<" || op === "<=";
        if (order === 1) return op === "<=" || op === ">=";
        if (order === 2) return op === ">" || op === ">=";
        return false;
      }
      if (op === "<") return left < right;
      if (op === "<=") return left <= right;
      if (op === ">") return left > right;
      return left >= right;
    }
  }
  return void 0;
}"#
                }
                UNOP => {
                    r#"function %unop%(op, value) {
  if (typeof value === "bigint") {
    if (op === "-") return %int%.negate(value);
    if (op === "~") return %int%.normalize(~value);
    if (op === "+") return value;
    if (op === "!") return !value;
  }
  const kind = typeof value;
  const has = kind === "object" || kind === "function" ? (iface, method) => value !== null && value !== undefined && %iface_has%(value, iface) && typeof value[method] === "function" : () => false;
  switch (op) {
    case "+":
      if (has("Positive", "positive")) return value.positive();
      return +value;
    case "-":
      if (has("Negation", "negate")) return value.negate();
      return -value;
    case "!":
      if (has("LogicalNot", "not")) return !!value.not();
      if (has("LogicalNot", "logicalNot")) return !!value.logicalNot();
      return !value;
    case "~":
      if (has("BitwiseNot", "bitwiseNot")) return value.bitwiseNot();
      return ~value;
  }
  return void 0;
}"#
                }
                INDEX_GET => {
                    r#"function %index_get%(object, key) {
  if (%global%.Array.isArray(object) || typeof object === "string") {
    const index = typeof key === "bigint" ? Number(key) : key;
    if (typeof index !== "number" || !Number.isSafeInteger(index) || index < 0 || index >= object.length) {
      %trap%("index out of bounds: " + key);
    }
    return object[index];
  }
  if (object === null || object === undefined) {
    %trap%("cannot read an index of nullish value");
  }
  if (%iface_has%(object, "IndexReadable") && typeof object.get === "function") {
    return object.get(key);
  }
  if (typeof object.get === "function" && !(object instanceof %global%.ArrayBufferView || object instanceof %global%.DataView)) {
    return object.get(key);
  }
  return object[typeof key === "bigint" ? Number(key) : key];
}"#
                }
                INDEX_SET => {
                    r#"function %index_set%(object, key, value) {
  if (object === null || object === undefined) {
    %trap%("cannot assign an index of nullish value");
  }
  if (%iface_has%(object, "IndexWritable") && typeof object.set === "function") {
    object.set(key, value);
    return value;
  }
  if (typeof object.set === "function" && !%global%.Array.isArray(object) && !%global%.ArrayBuffer.isView(object)) {
    object.set(key, value);
    return value;
  }
  if (%global%.ArrayBuffer.isView(object) && !(object instanceof %global%.DataView)) {
    object[typeof key === "bigint" ? Number(key) : key] = typeof value === "bigint" ? Number(value) : value;
    return value;
  }
  object[typeof key === "bigint" ? Number(key) : key] = value;
  return value;
}"#
                }
                BIND_METHOD => {
                    r#"const %bind_method% = (() => {
  const cache = new %global%.WeakMap();
  return (object, key) => {
    const value = object[key];
    if (typeof value !== "function") return value;
    if (object === null || object === undefined) return value;
    const kind = typeof object;
    if (kind !== "object" && kind !== "function") return value.bind(object);
    let methods = cache.get(object);
    if (methods === undefined) {
      methods = new %global%.Map();
      cache.set(object, methods);
    }
    let bindings = methods.get(key);
    if (bindings === undefined) {
      bindings = new %global%.Map();
      methods.set(key, bindings);
    }
    let bound = bindings.get(value);
    if (bound === undefined) {
      bound = value.bind(object);
      bindings.set(value, bound);
    }
    return bound;
  };
})();"#
                }
                VARIANT => {
                    r#"function %variant%(enumName, memberName, fields) {
  const tagName = enumName + "." + memberName;
  const build = function (...values) {
    if (values.length !== fields.length) {
      %trap%("variant " + tagName + " expects " + fields.length + " field(s)");
    }
    const object = {};
    for (let index = 0; index < fields.length; index += 1) {
      object[fields[index]] = values[index];
    }
    %global%.Object.defineProperty(object, "__tsp_tag", { value: build, enumerable: false });
    %global%.Object.defineProperty(object, "__tsp_tag_name", { value: tagName, enumerable: false });
    %global%.Object.defineProperty(object, "__tsp_fields", { value: values, enumerable: false });
    return %global%.Object.freeze(object);
  };
  %global%.Object.defineProperty(build, "__tsp_tag_name", { value: tagName });
  return build;
}"#
                }
                ITERATOR_RESULT => {
                    r#"const %iterator_result% = %global%.Object.freeze({
  Yield: %variant%("IteratorResult", "Yield", ["value"]),
  Done: %variant%("IteratorResult", "Done", ["value"]),
});"#
                }
                GEN => {
                    r#"function %gen%(inner) {
  let finished = false;
  const wrapper = {
    next() {
      if (finished) return %iterator_result%.Done(void 0);
      const step = inner.next();
      if (step.done) {
        finished = true;
        return %iterator_result%.Done(step.value);
      }
      return %iterator_result%.Yield(step.value);
    },
    iterator() {
      return wrapper;
    },
    dispose() {
      if (finished) return;
      finished = true;
      if (typeof inner.return === "function") inner.return();
    },
  };
  return wrapper;
}"#
                }
                ASYNC_GEN => {
                    r#"function %async_gen%(inner) {
  let finished = false;
  const wrapper = {
    async next() {
      if (finished) return %iterator_result%.Done(void 0);
      const step = await inner.next();
      if (step.done) {
        finished = true;
        return %iterator_result%.Done(step.value);
      }
      return %iterator_result%.Yield(step.value);
    },
    iterator() {
      return wrapper;
    },
    async dispose() {
      if (finished) return;
      finished = true;
      if (typeof inner.return === "function") await inner.return();
    },
  };
  return wrapper;
}"#
                }
                ITER => {
                    r#"function* %iter%(source) {
  if (%global%.Array.isArray(source)) {
    for (let index = 0; index < source.length; index += 1) yield source[index];
    return;
  }
  if (typeof source === "string") {
    for (const character of source) yield character;
    return;
  }
  if (source === null || source === undefined) {
    %trap%("cannot iterate a nullish value");
  }
  let iterator;
  if (typeof source.iterator === "function") iterator = source.iterator();
  else if (typeof source.next === "function") iterator = source;
  else %trap%("value is not iterable");
  let exhausted = false;
  try {
    while (true) {
      const result = iterator.next();
      if (result !== null && typeof result === "object") {
        if (result.__tsp_tag_name === "IteratorResult.Done") {
          exhausted = true;
          return result.value;
        }
        if (result.__tsp_tag_name === "IteratorResult.Yield") {
          yield result.value;
          continue;
        }
        if ("done" in result) {
          if (result.done) {
            exhausted = true;
            return result.value;
          }
          yield result.value;
          continue;
        }
      }
      %trap%("iterator.next() did not return an IteratorResult");
    }
  } finally {
    if (!exhausted && iterator && typeof iterator.dispose === "function") {
      iterator.dispose();
    }
  }
}"#
                }
                ASYNC_ITER => {
                    r#"async function* %async_iter%(source) {
  if (%global%.Array.isArray(source)) {
    for (let index = 0; index < source.length; index += 1) yield await source[index];
    return;
  }
  if (typeof source === "string") {
    for (const character of source) yield character;
    return;
  }
  if (source === null || source === undefined) {
    %trap%("cannot iterate a nullish value");
  }
  let iterator;
  if (typeof source.iterator === "function") iterator = source.iterator();
  else if (typeof source.next === "function") iterator = source;
  else %trap%("value is not iterable");
  let exhausted = false;
  try {
    while (true) {
      const result = await iterator.next();
      if (result !== null && typeof result === "object") {
        if (result.__tsp_tag_name === "IteratorResult.Done") {
          exhausted = true;
          return result.value;
        }
        if (result.__tsp_tag_name === "IteratorResult.Yield") {
          yield await result.value;
          continue;
        }
        if ("done" in result) {
          if (result.done) {
            exhausted = true;
            return result.value;
          }
          yield await result.value;
          continue;
        }
      }
      %trap%("iterator.next() did not return an IteratorResult");
    }
  } finally {
    if (!exhausted && iterator && typeof iterator.dispose === "function") {
      await iterator.dispose();
    }
  }
}"#
                }
                DISPOSE => {
                    r#"function %dispose%(resource) {
  if (resource === null || resource === undefined) return;
  if (typeof resource.dispose !== "function") {
    %trap%("resource does not implement dispose()");
  }
  resource.dispose();
}"#
                }
                DISPOSE_AWAIT => {
                    r#"async function %dispose_await%(resource) {
  if (resource === null || resource === undefined) return;
  if (typeof resource.dispose !== "function") {
    %trap%("resource does not implement dispose()");
  }
  await resource.dispose();
}"#
                }
                CAST => {
                    r#"function %cast%(value, check, typeName) {
  if (!check(value)) %trap%("cast to " + typeName + " failed");
  return value;
}"#
                }
                STD => {
                    r#"const %std% = (() => {
  const g = %global%;
  const make_iter = (inner) => {
    let finished = false;
    const wrapper = {
      next() {
        if (finished) return %iterator_result%.Done(void 0);
        const step = inner.next();
        if (step.done) {
          finished = true;
          return %iterator_result%.Done(step.value);
        }
        return %iterator_result%.Yield(step.value);
      },
      iterator() { return wrapper; },
      [g.Symbol.iterator]() { return wrapper; },
      dispose() {
        if (finished) return;
        finished = true;
        if (typeof inner.return === "function") inner.return();
      },
    };
    return wrapper;
  };
  const patch = (target, name, value) => {
    if (target && !g.Object.prototype.hasOwnProperty.call(target, name)) {
      g.Object.defineProperty(target, name, { value, configurable: true, writable: true });
    }
  };
  const replace = (target, name, value) => {
    if (target) {
      g.Object.defineProperty(target, name, { value, configurable: true, writable: true });
    }
  };
  const asNumber = (value) => typeof value === "bigint" ? Number(value) : value;
  const parseIntText = (text, radix) => {
    const source = g.String(text).trim();
    if (source.length === 0) return null;
    let sign = 1n;
    let index = 0;
    if (source[index] === "+" || source[index] === "-") {
      if (source[index] === "-") sign = -1n;
      index += 1;
    }
    let base = asNumber(radix);
    if (base === void 0) base = 10;
    if (!Number.isInteger(base) || base < 2 || base > 36) %trap%("radix must be between 2 and 36");
    if (base === 16 && (source.slice(index, index + 2) === "0x" || source.slice(index, index + 2) === "0X")) index += 2;
    if (base === 8 && (source.slice(index, index + 2) === "0o" || source.slice(index, index + 2) === "0O")) index += 2;
    if (base === 2 && (source.slice(index, index + 2) === "0b" || source.slice(index, index + 2) === "0B")) index += 2;
    if (index >= source.length) return null;
    let result = 0n;
    let digits = 0;
    const limit = sign < 0n ? -%int%.MIN : %int%.MAX;
    for (; index < source.length; index += 1) {
      const code = Number(source.charCodeAt(index));
      const digit = code >= 48 && code <= 57 ? code - 48 :
        code >= 65 && code <= 90 ? code - 55 :
        code >= 97 && code <= 122 ? code - 87 : -1;
      if (digit < 0 || digit >= base) break;
      result = result * BigInt(base) + BigInt(digit);
      digits += 1;
      if (result > limit) return null;
    }
    if (digits === 0) return null;
    result *= sign;
    if (result < %int%.MIN || result > %int%.MAX) return null;
    return result;
  };
  const parseIntPromise = (text, radix) => {
    const value = parseIntText(text, radix);
    return value === null ? TSPPromise.reject(new g.Error("invalid Int")) : TSPPromise.resolve(value);
  };
  const parseFloatPromise = (text, transform) => {
    const source = g.String(text).trim();
    if (source.length === 0) return TSPPromise.reject(new g.Error("invalid Float"));
    const isNaNSpelling = /^[+-]?NaN/.test(source);
    const value = isNaNSpelling ? g.Number.NaN : g.Number.parseFloat(source);
    if (g.Number.isNaN(value) && !isNaNSpelling) return TSPPromise.reject(new g.Error("invalid Float"));
    return TSPPromise.resolve(transform ? transform(value) : value);
  };
  const intType = (min, max, name) => ({
    getMinValue() { return min; },
    getMaxValue() { return max; },
    parse(text, radix) {
      return parseIntPromise(text, radix).then((value) => {
        if (value < min || value > max) {
          return TSPPromise.reject(new g.Error("integer out of range: " + name));
        }
        return value;
      });
    },
  });
  const Int = {
    getMinValue() { return %int%.MIN; },
    getMaxValue() { return %int%.MAX; },
    parse: parseIntPromise,
    Int8: intType(-128n, 127n, "Int8"),
    Int16: intType(-32768n, 32767n, "Int16"),
    Int32: intType(-(1n << 31n), (1n << 31n) - 1n, "Int32"),
    UInt8: intType(0n, 255n, "UInt8"),
    UInt16: intType(0n, 65535n, "UInt16"),
    UInt32: intType(0n, (1n << 32n) - 1n, "UInt32"),
    UInt64: intType(0n, (1n << 64n) - 1n, "UInt64"),
  };
  const Float = {
    getEpsilon() { return g.Number.EPSILON; },
    getMinValue() { return g.Number.MIN_VALUE; },
    getMaxValue() { return g.Number.MAX_VALUE; },
    getNaN() { return g.Number.NaN; },
    getPositiveInfinity() { return g.Number.POSITIVE_INFINITY; },
    getNegativeInfinity() { return g.Number.NEGATIVE_INFINITY; },
    parse(text) { return parseFloatPromise(text); },
    Float32: {
      getEpsilon() { return 2 ** -23; },
      getMinValue() { return 2 ** -149; },
      getMaxValue() { return 3.4028234663852886e38; },
      getNaN() { return g.Number.NaN; },
      getPositiveInfinity() { return g.Number.POSITIVE_INFINITY; },
      getNegativeInfinity() { return g.Number.NEGATIVE_INFINITY; },
      parse(text) { return parseFloatPromise(text, g.Math.fround); },
    },
  };
  const hashString = (text) => {
    let hash = 0n;
    for (let index = 0; index < text.length; index += 1) {
      hash = %int%.normalize(hash * 31n + BigInt(text.charCodeAt(index)));
    }
    return hash;
  };
  const hashFloat = (value) => {
    if (g.Number.isNaN(value) || value === 0) return 0n;
    const buffer = new g.ArrayBuffer(8);
    const view = new g.DataView(buffer);
    view.setFloat64(0, value, true);
    const bits = view.getBigUint64(0, true);
    return %int%.normalize(bits ^ (bits >> 32n));
  };
  const compare = (left, right) => {
    if (left < right) return 0;
    if (left > right) return 2;
    return 1;
  };
  const nativeBigIntToString = g.BigInt.prototype.toString;
  const nativeNumberToExponential = g.Number.prototype.toExponential;
  const nativeNumberToFixed = g.Number.prototype.toFixed;
  const nativeNumberToPrecision = g.Number.prototype.toPrecision;
  const nativeNumberToString = g.Number.prototype.toString;
  const nativeStringFromCharCode = g.String.fromCharCode;
  const nativeStringFromCodePoint = g.String.fromCodePoint;
  const nativeStringRaw = g.String.raw;
  const nativeStringCharAt = g.String.prototype.charAt;
  const nativeStringCharCodeAt = g.String.prototype.charCodeAt;
  const nativeStringCodePointAt = g.String.prototype.codePointAt;
  const nativeStringStartsWith = g.String.prototype.startsWith;
  const nativeStringEndsWith = g.String.prototype.endsWith;
  const nativeStringIncludes = g.String.prototype.includes;
  const nativeStringIndexOf = g.String.prototype.indexOf;
  const nativeStringLastIndexOf = g.String.prototype.lastIndexOf;
  const nativeStringPadStart = g.String.prototype.padStart;
  const nativeStringPadEnd = g.String.prototype.padEnd;
  const nativeStringSearch = g.String.prototype.search;
  const nativeStringSplit = g.String.prototype.split;
  const nativeStringSlice = g.String.prototype.slice;
  const nativeStringSubstring = g.String.prototype.substring;
  const nativeStringAt = g.String.prototype.at;
  const nativeStringRepeat = g.String.prototype.repeat;
  const nativeArrayAt = g.Array.prototype.at;
  const nativeArraySlice = g.Array.prototype.slice;
  const nativeArrayFlat = g.Array.prototype.flat;
  const nativeArraySort = g.Array.prototype.sort;
  const nativeArrayCopyWithin = g.Array.prototype.copyWithin;
  const nativeArrayWith = g.Array.prototype.with;
  const nativeArrayToSpliced = g.Array.prototype.toSpliced;
  const nativeArrayFill = g.Array.prototype.fill;
  const nativeArrayIncludes = g.Array.prototype.includes;
  const nativeArrayIndexOf = g.Array.prototype.indexOf;
  const nativeArrayLastIndexOf = g.Array.prototype.lastIndexOf;
  const nativeArraySplice = g.Array.prototype.splice;
  const nativeMathImul = g.Math.imul;
  const nativeMathClz32 = g.Math.clz32;
  const nativeRegExpEscape = g.RegExp.escape;
  replace(g.BigInt.prototype, "toString", function (radix) {
    const base = radix === void 0 ? void 0 : asNumber(radix);
    if (base !== void 0 && (!g.Number.isInteger(base) || base < 2 || base > 36)) {
      %trap%("radix must be between 2 and 36");
    }
    return nativeBigIntToString.call(this, base);
  });
  replace(g.BigInt.prototype, "add", function (operand) { return %int%.binary("+", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "subtract", function (operand) { return %int%.binary("-", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "multiply", function (operand) { return %int%.binary("*", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "divide", function (operand) { return %int%.binary("/", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "remainder", function (operand) { return %int%.binary("%", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "exponentiate", function (operand) { return %int%.binary("**", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "bitwiseAnd", function (operand) { return %int%.binary("&", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "bitwiseOr", function (operand) { return %int%.binary("|", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "bitwiseXor", function (operand) { return %int%.binary("^", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "leftShift", function (operand) { return %int%.binary("<<", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "rightShift", function (operand) { return %int%.binary(">>", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "unsignedRightShift", function (operand) { return %int%.binary(">>>", g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "positive", function () { return g.BigInt(this); });
  replace(g.BigInt.prototype, "negate", function () { return %int%.negate(g.BigInt(this)); });
  replace(g.BigInt.prototype, "bitwiseNot", function () { return %int%.normalize(~g.BigInt(this)); });
  replace(g.BigInt.prototype, "equals", function (operand) { return g.BigInt(this) === operand; });
  replace(g.BigInt.prototype, "compareTo", function (operand) { return compare(g.BigInt(this), operand); });
  replace(g.BigInt.prototype, "hashCode", function () { return g.BigInt(this); });
  replace(g.BigInt.prototype, "toFloat", function () { return g.Number(this); });
  replace(g.BigInt.prototype, "toInt", function () { return %int%.convert(this, %int%.MIN, %int%.MAX, "Int"); });
  replace(g.BigInt.prototype, "toInt8", function () { return %int%.convert(this, -128n, 127n, "Int8"); });
  replace(g.BigInt.prototype, "toInt16", function () { return %int%.convert(this, -32768n, 32767n, "Int16"); });
  replace(g.BigInt.prototype, "toInt32", function () { return %int%.convert(this, -(1n << 31n), (1n << 31n) - 1n, "Int32"); });
  replace(g.BigInt.prototype, "toUInt8", function () { return %int%.convert(this, 0n, 255n, "UInt8"); });
  replace(g.BigInt.prototype, "toUInt16", function () { return %int%.convert(this, 0n, 65535n, "UInt16"); });
  replace(g.BigInt.prototype, "toUInt32", function () { return %int%.convert(this, 0n, (1n << 32n) - 1n, "UInt32"); });
  replace(g.BigInt.prototype, "toUInt64", function () { return %int%.convert(this, 0n, (1n << 64n) - 1n, "UInt64"); });
  replace(g.Number.prototype, "isFinite", function () { return g.Number.isFinite(this); });
  replace(g.Number.prototype, "isNaN", function () { return g.Number.isNaN(this); });
  replace(g.Number.prototype, "isInteger", function () { return g.Number.isInteger(this); });
  replace(g.Number.prototype, "toExponential", function (digits) {
    const value = g.Number(this);
    const fractionDigits = digits === void 0 ? void 0 : asNumber(digits);
    if (fractionDigits !== void 0 && g.Number.isFinite(value) &&
        (!g.Number.isInteger(fractionDigits) || fractionDigits < 0 || fractionDigits > 100)) {
      %trap%("fractionDigits must be between 0 and 100");
    }
    return nativeNumberToExponential.call(value, fractionDigits);
  });
  replace(g.Number.prototype, "toFixed", function (digits) {
    const value = g.Number(this);
    const fractionDigits = digits === void 0 ? void 0 : asNumber(digits);
    if (fractionDigits !== void 0 && g.Number.isFinite(value) &&
        (!g.Number.isInteger(fractionDigits) || fractionDigits < 0 || fractionDigits > 100)) {
      %trap%("fractionDigits must be between 0 and 100");
    }
    return nativeNumberToFixed.call(value, fractionDigits);
  });
  replace(g.Number.prototype, "toPrecision", function (digits) {
    const value = g.Number(this);
    const precision = digits === void 0 ? void 0 : asNumber(digits);
    if (precision !== void 0 && g.Number.isFinite(value) &&
        (!g.Number.isInteger(precision) || precision < 1 || precision > 100)) {
      %trap%("precision must be between 1 and 100");
    }
    return nativeNumberToPrecision.call(value, precision);
  });
  replace(g.Number.prototype, "toString", function (radix) {
    const base = radix === void 0 ? void 0 : asNumber(radix);
    if (base !== void 0 && (!g.Number.isInteger(base) || base < 2 || base > 36)) {
      %trap%("radix must be between 2 and 36");
    }
    return nativeNumberToString.call(this, base);
  });
  replace(g.Number.prototype, "add", function (operand) { return g.Number(this) + operand; });
  replace(g.Number.prototype, "subtract", function (operand) { return g.Number(this) - operand; });
  replace(g.Number.prototype, "multiply", function (operand) { return g.Number(this) * operand; });
  replace(g.Number.prototype, "divide", function (operand) { return g.Number(this) / operand; });
  replace(g.Number.prototype, "remainder", function (operand) { return g.Number(this) % operand; });
  replace(g.Number.prototype, "exponentiate", function (operand) { return g.Number(this) ** operand; });
  replace(g.Number.prototype, "positive", function () { return +g.Number(this); });
  replace(g.Number.prototype, "negate", function () { return -g.Number(this); });
  replace(g.Number.prototype, "equals", function (operand) { return g.Number(this) === operand; });
  replace(g.Number.prototype, "compareTo", function (operand) {
    const value = g.Number(this);
    if (g.Number.isNaN(value) || g.Number.isNaN(operand)) return 3;
    return compare(value, operand);
  });
  replace(g.Number.prototype, "hashCode", function () { return hashFloat(g.Number(this)); });
  replace(g.Number.prototype, "toInt", function () {
    if (!g.Number.isFinite(this) || this < -9223372036854775808 || this >= 9223372036854775808) %trap%("Float is outside the Int range");
    return g.BigInt(g.Math.trunc(this));
  });
  replace(g.Number.prototype, "toFloat32", function () { return g.Math.fround(this); });
  replace(g.String, "fromCharCode", function (...values) { return nativeStringFromCharCode(...values.map(asNumber)); });
  replace(g.String, "fromCodePoint", function (...values) {
    const codePoints = values.map(asNumber);
    for (const codePoint of codePoints) {
      if (!g.Number.isInteger(codePoint) || codePoint < 0 || codePoint > 0x10ffff) {
        %trap%("invalid Unicode code point");
      }
    }
    return nativeStringFromCodePoint(...codePoints);
  });
  replace(g.String, "raw", function (template, ...substitutions) {
    if (typeof nativeStringRaw === "function") {
      return nativeStringRaw.call(g.String, template, ...substitutions);
    }
    const raw = template === null || template === void 0 ? void 0 : template.raw;
    if (raw === null || raw === void 0) %trap%("String.raw requires a template with raw segments");
    let result = "";
    const count = g.Math.max(0, raw.length);
    for (let index = 0; index < count; index += 1) {
      result += g.String(raw[index]);
      if (index + 1 < count && index < substitutions.length) result += g.String(substitutions[index]);
    }
    return result;
  });
  replace(g.String.prototype, "charAt", function (index) {
    return nativeStringCharAt.call(this, index === void 0 ? void 0 : asNumber(index));
  });
  replace(g.String.prototype, "charCodeAt", function (index) {
    const value = nativeStringCharCodeAt.call(this, asNumber(index));
    return g.Number.isNaN(value) ? void 0 : g.BigInt(value);
  });
  replace(g.String.prototype, "codePointAt", function (index) {
    const value = nativeStringCodePointAt.call(this, asNumber(index));
    return value === void 0 ? void 0 : g.BigInt(value);
  });
  replace(g.String.prototype, "startsWith", function (searchString, position) {
    return nativeStringStartsWith.call(this, searchString, position === void 0 ? void 0 : asNumber(position));
  });
  replace(g.String.prototype, "endsWith", function (searchString, endPosition) {
    return nativeStringEndsWith.call(this, searchString, endPosition === void 0 ? void 0 : asNumber(endPosition));
  });
  replace(g.String.prototype, "includes", function (searchString, position) {
    return nativeStringIncludes.call(this, searchString, position === void 0 ? void 0 : asNumber(position));
  });
  replace(g.String.prototype, "indexOf", function (searchString, position) {
    return g.BigInt(nativeStringIndexOf.call(this, searchString, position === void 0 ? void 0 : asNumber(position)));
  });
  replace(g.String.prototype, "lastIndexOf", function (searchString, position) {
    return g.BigInt(nativeStringLastIndexOf.call(this, searchString, position === void 0 ? void 0 : asNumber(position)));
  });
  replace(g.String.prototype, "padStart", function (targetLength, padString) {
    return nativeStringPadStart.call(this, asNumber(targetLength), padString);
  });
  replace(g.String.prototype, "padEnd", function (targetLength, padString) {
    return nativeStringPadEnd.call(this, asNumber(targetLength), padString);
  });
  replace(g.String.prototype, "search", function (pattern) {
    return g.BigInt(nativeStringSearch.call(this, pattern));
  });
  replace(g.String.prototype, "split", function (separator, limit) {
    return nativeStringSplit.call(this, separator, limit === void 0 ? void 0 : asNumber(limit));
  });
  replace(g.String.prototype, "slice", function (start, end) {
    return nativeStringSlice.call(this, asNumber(start), end === void 0 ? void 0 : asNumber(end));
  });
  replace(g.String.prototype, "substring", function (start, end) {
    return nativeStringSubstring.call(this, asNumber(start), end === void 0 ? void 0 : asNumber(end));
  });
  replace(g.String.prototype, "at", function (index) {
    return nativeStringAt.call(this, asNumber(index));
  });
  replace(g.String.prototype, "repeat", function (count) {
    const copies = asNumber(count);
    if (!g.Number.isFinite(copies) || copies < 0) %trap%("repeat count must be nonnegative");
    return nativeStringRepeat.call(this, copies);
  });
  replace(g.String.prototype, "add", function (operand) { return g.String(this) + operand; });
  replace(g.String.prototype, "equals", function (operand) { return g.String(this) === operand; });
  replace(g.String.prototype, "compareTo", function (operand) {
    return compare(g.String(this), operand);
  });
  replace(g.String.prototype, "hashCode", function () { return hashString(g.String(this)); });
  replace(g.Boolean.prototype, "not", function () { return !this.valueOf(); });
  replace(g.Boolean.prototype, "equals", function (operand) { return this.valueOf() === operand; });
  replace(g.Boolean.prototype, "hashCode", function () { return this.valueOf() ? 1n : 0n; });
  replace(g.RegExp, "parse", function (pattern, flags) {
    try {
      return TSPPromise.resolve(new g.RegExp(pattern, flags));
    } catch (error) {
      return TSPPromise.reject(new g.Error("" + error.message));
    }
  });
  replace(g.RegExp, "escape", function (text) {
    const value = g.String(text);
    if (typeof nativeRegExpEscape === "function") return nativeRegExpEscape(value);
    return value.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&");
  });
  patch(g.String.prototype, "iterator", function () {
    return make_iter(this[g.Symbol.iterator]());
  });
  replace(g.Array.prototype, "at", function (index) {
    return nativeArrayAt.call(this, asNumber(index));
  });
  replace(g.Array.prototype, "slice", function (start, end) {
    return nativeArraySlice.call(
      this,
      start === void 0 ? void 0 : asNumber(start),
      end === void 0 ? void 0 : asNumber(end)
    );
  });
  replace(g.Array.prototype, "flat", function (depth) {
    return nativeArrayFlat.call(this, depth === void 0 ? void 0 : asNumber(depth));
  });
  replace(g.Array.prototype, "sort", function (compareFn) {
    if (typeof compareFn !== "function") return nativeArraySort.call(this);
    return nativeArraySort.call(this, (left, right) => asNumber(compareFn(left, right)));
  });
  replace(g.Array.prototype, "copyWithin", function (target, start, end) {
    return nativeArrayCopyWithin.call(
      this,
      asNumber(target),
      asNumber(start),
      end === void 0 ? void 0 : asNumber(end)
    );
  });
  replace(g.Array.prototype, "with", function (index, value) {
    return nativeArrayWith.call(this, asNumber(index), value);
  });
  replace(g.Array.prototype, "toSpliced", function (start, skipCount, ...items) {
    return nativeArrayToSpliced.call(
      this,
      start === void 0 ? void 0 : asNumber(start),
      skipCount === void 0 ? void 0 : asNumber(skipCount),
      ...items
    );
  });
  replace(g.Array.prototype, "fill", function (value, start, end) {
    return nativeArrayFill.call(
      this,
      value,
      start === void 0 ? void 0 : asNumber(start),
      end === void 0 ? void 0 : asNumber(end)
    );
  });
  replace(g.Array.prototype, "includes", function (value, fromIndex) {
    return nativeArrayIncludes.call(
      this,
      value,
      fromIndex === void 0 ? void 0 : asNumber(fromIndex)
    );
  });
  replace(g.Array.prototype, "indexOf", function (value, fromIndex) {
    return g.BigInt(nativeArrayIndexOf.call(
      this,
      value,
      fromIndex === void 0 ? void 0 : asNumber(fromIndex)
    ));
  });
  replace(g.Array.prototype, "lastIndexOf", function (value, fromIndex) {
    const index = fromIndex === void 0
      ? nativeArrayLastIndexOf.call(this, value)
      : nativeArrayLastIndexOf.call(this, value, asNumber(fromIndex));
    return g.BigInt(index);
  });
  replace(g.Array.prototype, "splice", function (start, deleteCount, ...items) {
    return nativeArraySplice.call(
      this,
      asNumber(start),
      deleteCount === void 0 ? void 0 : asNumber(deleteCount),
      ...items
    );
  });
  patch(g.Array.prototype, "get", function (index) {
    index = asNumber(index);
    if (typeof index !== "number" || !Number.isSafeInteger(index) || index < 0 || index >= this.length) {
      %trap%("index out of bounds: " + index);
    }
    return this[index];
  });
  patch(g.Array.prototype, "set", function (index, value) {
    index = asNumber(index);
    if (typeof index !== "number" || !Number.isSafeInteger(index) || index < 0 || index >= this.length) {
      %trap%("index out of bounds: " + index);
    }
    this[index] = value;
  });
  replace(g.Math, "imul", function (left, right) {
    return g.BigInt(nativeMathImul(asNumber(left), asNumber(right)));
  });
  replace(g.Math, "clz32", function (value) {
    return g.BigInt(nativeMathClz32(asNumber(value)));
  });
  const array_iterator = g.Array.prototype[g.Symbol.iterator];
  patch(g.Array.prototype, "iterator", function () {
    return make_iter(array_iterator.call(this));
  });
  patch(g.Array.prototype, "values", function () {
    return make_iter(array_iterator.call(this));
  });
  const array_entries = g.Array.prototype.entries;
  patch(g.Array.prototype, "entries", function () {
    return make_iter(array_entries.call(this));
  });
  const array_keys = g.Array.prototype.keys;
  patch(g.Array.prototype, "keys", function () {
    return make_iter(array_keys.call(this));
  });
  const map_entries = g.Map.prototype.entries;
  const map_keys = g.Map.prototype.keys;
  const map_values = g.Map.prototype.values;
  patch(g.Map.prototype, "iterator", function () { return make_iter(map_entries.call(this)); });
  patch(g.Map.prototype, "entries", function () { return make_iter(map_entries.call(this)); });
  patch(g.Map.prototype, "keys", function () { return make_iter(map_keys.call(this)); });
  patch(g.Map.prototype, "values", function () { return make_iter(map_values.call(this)); });
  const set_values = g.Set.prototype.values;
  patch(g.Set.prototype, "iterator", function () { return make_iter(set_values.call(this)); });
  patch(g.Set.prototype, "values", function () { return make_iter(set_values.call(this)); });
  patch(g.Set.prototype, "keys", function () { return make_iter(set_values.call(this)); });
  const tag = (target, names) => {
    if (target && !target[%ifaces%]) {
      g.Object.defineProperty(target, %ifaces%, { value: new g.Set(names), configurable: true });
    }
  };
  tag(g.Array.prototype, ["Iterable", "IndexReadable", "IndexWritable", "ReadonlyArray", "Equatable"]);
  tag(g.Map.prototype, ["Iterable", "IndexReadable", "ReadonlyMap", "Equatable"]);
  tag(g.Set.prototype, ["Iterable", "ReadonlySet", "Equatable"]);
  tag(g.String.prototype, ["Equatable", "Comparable", "Iterable", "IndexReadable"]);
  tag(g.Date.prototype, ["Comparable", "Equatable"]);
  patch(g.Math, "sumPrecise", function (items) {
    let total = 0;
    for (const value of %iter%(items)) total += typeof value === "bigint" ? Number(value) : value;
    return total;
  });
  const SRS = g.Object.freeze({
    Fulfilled: %variant%("PromiseSettledResult", "Fulfilled", ["value"]),
    Rejected: %variant%("PromiseSettledResult", "Rejected", ["reason"]),
  });
  const to_array = (values) => {
    if (typeof values === "string") return g.Array.from(values);
    if (g.Array.isArray(values)) return values.slice();
    const out = [];
    for (const value of %iter%(values)) out.push(value);
    return out;
  };
  const BasePromise = g.Promise;
  class TSPPromise extends BasePromise {
    static all(values) {
      const items = to_array(values);
      if (items.length === 0) return new TSPPromise(() => {});
      return super.all(items);
    }
    static allSettled(values) {
      const items = to_array(values);
      if (items.length === 0) return new TSPPromise(() => {});
      return super.allSettled(items).then((results) =>
        results.map((result) =>
          result.status === "fulfilled" ? SRS.Fulfilled(result.value) : SRS.Rejected(result.reason)
        )
      );
    }
    static race(values) {
      const items = to_array(values);
      if (items.length === 0) return new TSPPromise(() => {});
      return super.race(items);
    }
    static any(values) {
      const items = to_array(values);
      if (items.length === 0) return TSPPromise.reject(new g.Error("all promises were rejected"));
      return super.any(items);
    }
    static withResolvers() {
      let resolve;
      let reject;
      const promise = new TSPPromise((res, rej) => { resolve = res; reject = rej; });
      return { promise, resolve, reject };
    }
  }
  const numericArray = (Base) => class extends Base {
    constructor(value, byteOffset, length) {
      if (typeof value === "bigint") {
        super(Number(value));
      } else if (g.Array.isArray(value)) {
        super(value.map(asNumber));
      } else {
        super(value, byteOffset === void 0 ? void 0 : asNumber(byteOffset), length === void 0 ? void 0 : asNumber(length));
      }
    }
  };
  class TSPArrayBuffer extends g.ArrayBuffer {
    constructor(length) {
      super(asNumber(length));
    }
  }
  class TSPDataView extends g.DataView {
    constructor(buffer, byteOffset, byteLength) {
      super(
        buffer,
        byteOffset === void 0 ? void 0 : asNumber(byteOffset),
        byteLength === void 0 ? void 0 : asNumber(byteLength)
      );
    }
  }
  const TSPInt8Array = numericArray(g.Int8Array);
  const TSPUint8Array = numericArray(g.Uint8Array);
  const TSPUint8ClampedArray = numericArray(g.Uint8ClampedArray);
  const TSPInt16Array = numericArray(g.Int16Array);
  const TSPUint16Array = numericArray(g.Uint16Array);
  const TSPInt32Array = numericArray(g.Int32Array);
  const TSPUint32Array = numericArray(g.Uint32Array);
  const TSPFloat16Array = numericArray(g.Float16Array || g.Float32Array);
  const TSPFloat32Array = numericArray(g.Float32Array);
  const TSPFloat64Array = numericArray(g.Float64Array);
  const dataViewMethods = [
    "getInt8", "getUint8", "getInt16", "getUint16", "getInt32", "getUint32",
    "getFloat16", "getFloat32", "getFloat64", "getBigInt64", "getBigUint64",
    "setInt8", "setUint8", "setInt16", "setUint16", "setInt32", "setUint32",
    "setFloat16", "setFloat32", "setFloat64", "setBigInt64", "setBigUint64",
  ];
  for (const name of dataViewMethods) {
    const native = g.DataView.prototype[name];
    if (typeof native === "function") {
      replace(g.DataView.prototype, name, function (...args) {
        return native.apply(this, args.map(asNumber));
      });
    }
  }
  const TSPJSON = {
    parse(text) { return g.JSON.parse(text); },
    stringify(value, replacer, space) {
      if (replacer !== void 0 && typeof replacer !== "function") {
        return g.JSON.stringify(value, replacer, space);
      }
      const convert = function (key, item) {
        const normalized = typeof item === "bigint" ? Number(item) : item;
        return typeof replacer === "function" ? replacer.call(this, key, normalized) : normalized;
      };
      return g.JSON.stringify(value, convert, space);
    },
    rawJSON(text) { return g.JSON.rawJSON ? g.JSON.rawJSON(text) : text; },
    isRawJSON(value) { return g.JSON.isRawJSON ? g.JSON.isRawJSON(value) : false; },
  };
  return {
    Object: g.Object,
    Int,
    Float,
    String: g.String,
    Boolean: g.Boolean,
    Symbol: g.Symbol,
    Error: g.Error,
    RegExp: g.RegExp,
    Array: g.Array,
    Map: g.Map,
    Set: g.Set,
    WeakMap: g.WeakMap,
    WeakSet: g.WeakSet,
    Promise: TSPPromise,
    PromiseSettledResult: SRS,
    IteratorResult: %iterator_result%,
    Ordering: %ordering%,
    Math: g.Math,
    JSON: TSPJSON,
    Date: g.Date,
    ArrayBuffer: TSPArrayBuffer,
    SharedArrayBuffer: g.SharedArrayBuffer,
    DataView: TSPDataView,
    Int8Array: TSPInt8Array,
    Uint8Array: TSPUint8Array,
    Uint8ClampedArray: TSPUint8ClampedArray,
    Int16Array: TSPInt16Array,
    Uint16Array: TSPUint16Array,
    Int32Array: TSPInt32Array,
    Uint32Array: TSPUint32Array,
    Float16Array: TSPFloat16Array,
    Float32Array: TSPFloat32Array,
    Float64Array: TSPFloat64Array,
    Atomics: g.Atomics,
    TextEncoder: g.TextEncoder,
    TextDecoder: g.TextDecoder,
    AbortController: g.AbortController,
    AbortSignal: g.AbortSignal,
    setTimeout(callback, delay, ...args) { return g.setTimeout(callback, asNumber(delay), ...args); },
    clearTimeout: g.clearTimeout,
    setInterval: g.setInterval,
    clearInterval: g.clearInterval,
  };
})();"#
                }
                _ => "",
            };
            let mut rendered_snippet = snippet.to_owned();
            for (dep_key, _) in ORDER {
                if let Some(dep_name) = self.names.get(dep_key) {
                    rendered_snippet = rendered_snippet.replace(&format!("%{dep_key}%"), dep_name);
                }
            }
            rendered_snippet = rendered_snippet
                .replace("%desc_prim_d%", &format!("{}_prim", self.names[DESC]))
                .replace("%desc_class_d%", &format!("{}_class", self.names[DESC]))
                .replace("%desc_iface_d%", &format!("{}_iface", self.names[DESC]))
                .replace("%desc_union_d%", &format!("{}_union", self.names[DESC]))
                .replace("%desc_inter_d%", &format!("{}_inter", self.names[DESC]))
                .replace("%desc_array_d%", &format!("{}_array", self.names[DESC]))
                .replace("%desc_tuple_d%", &format!("{}_tuple", self.names[DESC]))
                .replace("%desc_literal_d%", &format!("{}_literal", self.names[DESC]))
                .replace("%desc_enum_d%", &format!("{}_enum", self.names[DESC]))
                .replace("%desc_any_d%", &format!("{}_any", self.names[DESC]))
                .replace("%same_desc_d%", &format!("{}_same", self.names[DESC]))
                .replace(
                    "%instanceof_class_d%",
                    &format!("{}_instanceof_class", self.names[DESC]),
                )
                .replace(
                    "%instanceof_desc_d%",
                    &format!("{}_instanceof_desc", self.names[DESC]),
                )
                .replace(
                    "%current_fn_targ_d%",
                    &format!("{}_fn_targ", self.names[DESC]),
                );
            rendered.push_str(&rendered_snippet);
            rendered.push('\n');
            rendered.push('\n');
        }
        rendered
    }
}
