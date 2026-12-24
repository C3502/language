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
pub(crate) const AWAIT: &str = "await";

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
    (AWAIT, "__tsp_await"),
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
        ASYNC_ITER => &[TRAP, GLOBAL, AWAIT],
        DISPOSE | CAST => &[TRAP],
        DISPOSE_AWAIT => &[TRAP, AWAIT],
        STD => &[
            GLOBAL,
            IFACES,
            IFACE_HAS,
            VARIANT,
            ITERATOR_RESULT,
            ITER,
            TRAP,
            IS_TRAP,
            INT,
            ORDERING,
            AWAIT,
        ],
        AWAIT => &[GLOBAL, STD],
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
    if (typeof right !== "bigint" && (op === "==" || op === "===" || op === "!=" || op === "!==")) {
      return op === "!=" || op === "!==";
    }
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
    __tsp_async: true,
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
    for (let index = 0; index < source.length; index += 1) yield (await %await%(source[index])).value;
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
      const result = (await %await%(iterator.next())).value;
      if (result !== null && typeof result === "object") {
        if (result.__tsp_tag_name === "IteratorResult.Done") {
          exhausted = true;
          return result.value;
        }
        if (result.__tsp_tag_name === "IteratorResult.Yield") {
          yield (await %await%(result.value)).value;
          continue;
        }
        if ("done" in result) {
          if (result.done) {
            exhausted = true;
            return result.value;
          }
          yield (await %await%(result.value)).value;
          continue;
        }
      }
      %trap%("iterator.next() did not return an IteratorResult");
    }
  } finally {
    if (!exhausted && iterator && typeof iterator.dispose === "function") {
      (await %await%(iterator.dispose())).value;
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
  (await %await%(resource.dispose())).value;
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
  const BasePromise = g.Promise;
  const baseThen = BasePromise.prototype.then;
  const box_marker = g.Symbol.for("tsp.box");
  const is_boxed = (value) =>
    value !== null && typeof value === "object" && value[box_marker] === true;
  const unbox_value = (value) => (is_boxed(value) ? value.value : value);
  const box_value = (value) => {
    if (value !== null && (typeof value === "object" || typeof value === "function") &&
        !is_boxed(value) &&
        !(value instanceof BasePromise) &&
        typeof value.then === "function") {
      return { [box_marker]: true, value };
    }
    return value;
  };
  const ensure_boxed = (value) => (is_boxed(value) ? value : box_value(value));
  const await_value = (value) => %await%(value);
  const read_step = (result) => {
    if (result !== null && typeof result === "object") {
      if (result.__tsp_tag_name === "IteratorResult.Done") return { done: true, value: result.value };
      if (result.__tsp_tag_name === "IteratorResult.Yield") return { done: false, value: result.value };
      if ("done" in result) return { done: !!result.done, value: result.value };
    }
    %trap%("iterator.next() did not return an IteratorResult");
  };
  const normalize_limit = (limit) => {
    if (typeof limit === "bigint") {
      if (limit < 0n) %trap%("limit must be nonnegative");
      return limit > 9007199254740991n ? g.Number.POSITIVE_INFINITY : Number(limit);
    }
    if (typeof limit !== "number" || !g.Number.isInteger(limit) || limit < 0) {
      %trap%("limit must be a nonnegative Int");
    }
    return limit;
  };
  const normalize_key = (key) => (typeof key === "number" && key === 0) ? 0 : key;
  const tsp_eq = (left, right) => {
    if (left === null || left === undefined) return left === right;
    const kind = typeof left;
    if ((kind === "object" || kind === "function") &&
        %iface_has%(left, "Equatable") && typeof left.equals === "function") {
      return !!left.equals(right);
    }
    return left === right;
  };
  const key_eq = (left, right) => {
    if (left === right) return true;
    if (typeof left === "number" && typeof right === "number") {
      return left !== left && right !== right;
    }
    if (left === null || left === undefined || right === null || right === undefined) return false;
    const leftKind = typeof left;
    const rightKind = typeof right;
    if ((leftKind !== "object" && leftKind !== "function") ||
        (rightKind !== "object" && rightKind !== "function")) {
      return false;
    }
    if (%iface_has%(left, "Hashable") && %iface_has%(right, "Hashable")) {
      const leftHash = left.hashCode();
      const rightHash = right.hashCode();
      if (leftHash !== rightHash) return false;
      return !!left.equals(right);
    }
    return false;
  };
  const has_helpers = (value) => value !== null && value !== undefined &&
    (typeof value === "object" || typeof value === "function") &&
    typeof value.next === "function" &&
    typeof value.iterator === "function" &&
    typeof value.map === "function" &&
    typeof value.filter === "function" &&
    typeof value.flatMap === "function" &&
    typeof value.take === "function" &&
    typeof value.drop === "function" &&
    typeof value.forEach === "function" &&
    typeof value.reduce === "function" &&
    typeof value.toArray === "function" &&
    typeof value.every === "function" &&
    typeof value.some === "function" &&
    typeof value.find === "function" &&
    typeof value.dispose === "function";
  const iter_ifaces = new g.Set(["Iterator", "Iterable", "IteratorObject", "Disposable"]);
  const make_step = (done, value) => {
    const result = { done: !!done, value };
    g.Object.defineProperty(result, "__tsp_tag", {
      value: done ? %iterator_result%.Done : %iterator_result%.Yield,
      enumerable: false
    });
    g.Object.defineProperty(result, "__tsp_tag_name", {
      value: done ? "IteratorResult.Done" : "IteratorResult.Yield",
      enumerable: false
    });
    g.Object.defineProperty(result, "__tsp_fields", { value: [value], enumerable: false });
    return result;
  };
  const iter_helpers = {
    map(mapper) {
      const source = this;
      return make_iter((function* () {
        let index = 0n;
        for (const value of %iter%(source)) {
          yield mapper(value, index);
          index += 1n;
        }
      })());
    },
    filter(predicate) {
      const source = this;
      return make_iter((function* () {
        let index = 0n;
        for (const value of %iter%(source)) {
          if (predicate(value, index)) yield value;
          index += 1n;
        }
      })());
    },
    flatMap(mapper) {
      const source = this;
      return make_iter((function* () {
        let index = 0n;
        for (const value of %iter%(source)) {
          const inner = mapper(value, index);
          index += 1n;
          yield* %iter%(inner);
        }
      })());
    },
    take(limit) {
      const source = this;
      const maximum = normalize_limit(limit);
      return make_iter((function* () {
        if (maximum === 0) {
          if (typeof source.dispose === "function") source.dispose();
          else if (typeof source.return === "function") source.return();
          return;
        }
        let count = 0;
        for (const value of %iter%(source)) {
          yield value;
          count += 1;
          if (count >= maximum) return;
        }
      })());
    },
    drop(limit) {
      const source = this;
      const maximum = normalize_limit(limit);
      return make_iter((function* () {
        let skipped = 0;
        for (const value of %iter%(source)) {
          if (skipped < maximum) {
            skipped += 1;
            continue;
          }
          yield value;
        }
      })());
    },
    forEach(procedure) {
      const source = this;
      let index = 0n;
      for (const value of %iter%(source)) {
        procedure(value, index);
        index += 1n;
      }
    },
    reduce(reducer, ...rest) {
      const source = this;
      const hasInitial = rest.length > 0;
      let accumulator = hasInitial ? rest[0] : void 0;
      let hasAccumulator = hasInitial;
      let index = 0n;
      for (const value of %iter%(source)) {
        if (!hasAccumulator) {
          accumulator = value;
          hasAccumulator = true;
          index = 1n;
          continue;
        }
        accumulator = reducer(accumulator, value, index);
        index += 1n;
      }
      if (!hasAccumulator) %trap%("reduce of empty iterator with no initial value");
      return accumulator;
    },
    toArray() {
      const out = [];
      for (const value of %iter%(this)) out[out.length] = value;
      return out;
    },
    every(predicate) {
      const source = this;
      let index = 0n;
      for (const value of %iter%(source)) {
        if (!predicate(value, index)) return false;
        index += 1n;
      }
      return true;
    },
    some(predicate) {
      const source = this;
      let index = 0n;
      for (const value of %iter%(source)) {
        if (predicate(value, index)) return true;
        index += 1n;
      }
      return false;
    },
    find(predicate) {
      const source = this;
      let index = 0n;
      for (const value of %iter%(source)) {
        if (predicate(value, index)) return value;
        index += 1n;
      }
      return void 0;
    },
  };
  const make_iter = (inner) => {
    let finished = false;
    const release = () => {
      if (finished) return;
      finished = true;
      if (inner && typeof inner.dispose === "function") inner.dispose();
      else if (inner && typeof inner.return === "function") inner.return();
    };
    const wrapper = g.Object.create(iter_helpers);
    wrapper.next = function () {
      if (finished) return make_step(true, void 0);
      const step = read_step(inner.next());
      if (step.done) {
        finished = true;
        return make_step(true, step.value);
      }
      return make_step(false, step.value);
    };
    wrapper.iterator = function () { return wrapper; };
    wrapper.dispose = function () { release(); };
    if (g.Symbol.iterator !== undefined) wrapper[g.Symbol.iterator] = function () { return wrapper; };
    if (g.Symbol.dispose !== undefined) wrapper[g.Symbol.dispose] = function () { release(); };
    g.Object.defineProperty(wrapper, %ifaces%, { value: iter_ifaces, configurable: true });
    return wrapper;
  };
  const define_ifaces = (target, names) => {
    if (target && !target[%ifaces%]) {
      g.Object.defineProperty(target, %ifaces%, { value: new g.Set(names), configurable: true });
    }
  };
  const install_iterator_defaults = (proto) => {
    if (proto === null || proto === undefined) return;
    const define = (key, value) => {
      g.Object.defineProperty(proto, key, { value, configurable: true, writable: true });
    };
    for (const key of g.Object.keys(iter_helpers)) {
      if (typeof proto[key] !== "function") define(key, iter_helpers[key]);
    }
    if (typeof proto.iterator !== "function") define("iterator", function () { return this; });
    if (g.Symbol.iterator !== undefined && typeof proto[g.Symbol.iterator] !== "function") {
      define(g.Symbol.iterator, function () { return this; });
    }
    if (typeof proto.dispose !== "function") {
      define("dispose", function () {
        if (typeof this.return === "function") return this.return();
      });
    }
    if (g.Symbol.dispose !== undefined && typeof proto[g.Symbol.dispose] !== "function") {
      define(g.Symbol.dispose, function () { return this.dispose(); });
    }
  };
  const Iterator = function Iterator() {};
  g.Object.defineProperty(Iterator, g.Symbol.hasInstance, {
    value: (value) => %iface_has%(value, "Iterator"),
  });
  Iterator.installDefaults = install_iterator_defaults;
  Iterator.from = function (source) {
    if (source === null || source === undefined) {
      %trap%("Iterator.from requires an iterable or iterator");
    }
    let cursor;
    if (typeof source === "string") {
      cursor = source[g.Symbol.iterator]();
    } else {
      const kind = typeof source;
      if (kind !== "object" && kind !== "function") {
        %trap%("Iterator.from requires an iterable or iterator");
      }
      if (typeof source.iterator === "function") cursor = source.iterator();
      else if (typeof source.next === "function") cursor = source;
      else if (g.Symbol.iterator !== undefined && typeof source[g.Symbol.iterator] === "function") {
        cursor = source[g.Symbol.iterator]();
      } else {
        %trap%("Iterator.from requires an iterable or iterator");
      }
    }
    if (cursor === null || cursor === undefined) %trap%("iterator() did not return an iterator");
    if (has_helpers(cursor)) return cursor;
    return make_iter(cursor);
  };
  Iterator.concat = function (...items) {
    const open = (source) => {
      if (source === null || source === undefined) {
        %trap%("Iterator.concat requires iterable sources");
      }
      if (typeof source === "string") return source[g.Symbol.iterator]();
      const kind = typeof source;
      if (kind !== "object" && kind !== "function") {
        %trap%("Iterator.concat requires iterable sources");
      }
      if (typeof source.iterator === "function") return source.iterator();
      if (typeof source.next === "function") return source;
      if (g.Symbol.iterator !== undefined && typeof source[g.Symbol.iterator] === "function") {
        return source[g.Symbol.iterator]();
      }
      %trap%("Iterator.concat requires iterable sources");
    };
    return make_iter((function* () {
      for (const source of items) {
        const cursor = open(source);
        let exhausted = false;
        try {
          while (true) {
            const step = read_step(cursor.next());
            if (step.done) {
              exhausted = true;
              break;
            }
            yield step.value;
          }
        } finally {
          if (!exhausted && cursor) {
            if (typeof cursor.dispose === "function") cursor.dispose();
            else if (typeof cursor.return === "function") cursor.return();
          }
        }
      }
    })());
  };
  const read_set_like_size = (other) => {
    if (other === null || other === undefined) %trap%("set-like operand is nullish");
    const raw = other.size;
    if (typeof raw === "bigint") {
      if (raw < 0n) %trap%("set-like size must be nonnegative");
      return raw > 9007199254740991n ? g.Number.POSITIVE_INFINITY : Number(raw);
    }
    if (typeof raw === "number") {
      if (!g.Number.isInteger(raw) || raw < 0) %trap%("set-like size must be nonnegative");
      return raw;
    }
    %trap%("set-like size must be a nonnegative Int");
  };
  class TSPSet {
    constructor(iterable) {
      this._entries = [];
      this._size = 0;
      if (iterable !== void 0) {
        for (const value of %iter%(iterable)) this.add(value);
      }
    }
    get size() { return g.BigInt(this._size); }
    _find(normalized) {
      for (let index = 0; index < this._entries.length; index += 1) {
        const entry = this._entries[index];
        if (entry.active && key_eq(entry.value, normalized)) return index;
      }
      return -1;
    }
    add(value) {
      const normalized = normalize_key(value);
      if (this._find(normalized) < 0) {
        this._entries.push({ value: normalized, active: true });
        this._size += 1;
      }
      return this;
    }
    clear() {
      for (const entry of this._entries) entry.active = false;
      this._size = 0;
    }
    delete(value) {
      const index = this._find(normalize_key(value));
      if (index < 0) return false;
      this._entries[index].active = false;
      this._size -= 1;
      return true;
    }
    has(value) { return this._find(normalize_key(value)) >= 0; }
    clone() {
      const copy = new TSPSet();
      for (const entry of this._entries) {
        if (entry.active) copy.add(entry.value);
      }
      return copy;
    }
    entries() {
      const self = this;
      return make_iter((function* () {
        let index = 0;
        while (index < self._entries.length) {
          const entry = self._entries[index];
          index += 1;
          if (entry.active) yield [entry.value, entry.value];
        }
      })());
    }
    keys() {
      const self = this;
      return make_iter((function* () {
        let index = 0;
        while (index < self._entries.length) {
          const entry = self._entries[index];
          index += 1;
          if (entry.active) yield entry.value;
        }
      })());
    }
    values() { return this.keys(); }
    iterator() { return this.keys(); }
    [g.Symbol.iterator]() { return this.keys(); }
    forEach(callback) {
      for (let index = 0; index < this._entries.length; index += 1) {
        const entry = this._entries[index];
        if (entry.active) callback(entry.value, entry.value, this);
      }
    }
    difference(other) {
      const result = new TSPSet();
      const otherSize = read_set_like_size(other);
      if (this._size <= otherSize) {
        for (const entry of this._entries) {
          if (entry.active && !other.has(entry.value)) result.add(entry.value);
        }
      } else {
        for (const entry of this._entries) {
          if (entry.active) result.add(entry.value);
        }
        for (const value of %iter%(other.keys())) result.delete(value);
      }
      return result;
    }
    intersection(other) {
      const result = new TSPSet();
      const otherSize = read_set_like_size(other);
      if (this._size <= otherSize) {
        for (const entry of this._entries) {
          if (entry.active && other.has(entry.value)) result.add(entry.value);
        }
      } else {
        for (const value of %iter%(other.keys())) {
          if (this.has(value)) result.add(value);
        }
      }
      return result;
    }
    isDisjointFrom(other) {
      const otherSize = read_set_like_size(other);
      if (this._size <= otherSize) {
        for (const entry of this._entries) {
          if (entry.active && other.has(entry.value)) return false;
        }
        return true;
      }
      for (const value of %iter%(other.keys())) {
        if (this.has(value)) return false;
      }
      return true;
    }
    isSubsetOf(other) {
      const otherSize = read_set_like_size(other);
      if (this._size > otherSize) return false;
      for (const entry of this._entries) {
        if (entry.active && !other.has(entry.value)) return false;
      }
      return true;
    }
    isSupersetOf(other) {
      const otherSize = read_set_like_size(other);
      if (this._size < otherSize) return false;
      for (const value of %iter%(other.keys())) {
        if (!this.has(value)) return false;
      }
      return true;
    }
    union(other) {
      const result = new TSPSet();
      for (const entry of this._entries) {
        if (entry.active) result.add(entry.value);
      }
      for (const value of %iter%(other.keys())) result.add(value);
      return result;
    }
    symmetricDifference(other) {
      const result = new TSPSet();
      for (const entry of this._entries) {
        if (entry.active && !other.has(entry.value)) result.add(entry.value);
      }
      for (const value of %iter%(other.keys())) {
        if (!this.has(value)) result.add(value);
      }
      return result;
    }
  }
  define_ifaces(TSPSet.prototype, [
    "Iterable", "ReadonlySet", "ReadonlySetLike", "Equatable", "Cloneable"
  ]);
  class TSPMap {
    constructor(iterable) {
      this._entries = [];
      this._size = 0;
      if (iterable !== void 0) {
        for (const pair of %iter%(iterable)) this.set(pair[0], pair[1]);
      }
    }
    get size() { return g.BigInt(this._size); }
    _find(normalized) {
      for (let index = 0; index < this._entries.length; index += 1) {
        const entry = this._entries[index];
        if (entry.active && key_eq(entry.key, normalized)) return index;
      }
      return -1;
    }
    clear() {
      for (const entry of this._entries) entry.active = false;
      this._size = 0;
    }
    delete(key) {
      const index = this._find(normalize_key(key));
      if (index < 0) return false;
      this._entries[index].active = false;
      this._size -= 1;
      return true;
    }
    get(key) {
      const index = this._find(normalize_key(key));
      return index < 0 ? undefined : this._entries[index].value;
    }
    has(key) { return this._find(normalize_key(key)) >= 0; }
    clone() {
      const copy = new TSPMap();
      for (const entry of this._entries) {
        if (entry.active) copy.set(entry.key, entry.value);
      }
      return copy;
    }
    set(key, value) {
      const normalized = normalize_key(key);
      const index = this._find(normalized);
      if (index >= 0) {
        this._entries[index].value = value;
      } else {
        this._entries.push({ key: normalized, value, active: true });
        this._size += 1;
      }
      return this;
    }
    getOrInsert(key, value) {
      const normalized = normalize_key(key);
      const index = this._find(normalized);
      if (index >= 0) return this._entries[index].value;
      this._entries.push({ key: normalized, value, active: true });
      this._size += 1;
      return value;
    }
    getOrInsertComputed(key, callback) {
      const normalized = normalize_key(key);
      const index = this._find(normalized);
      if (index >= 0) return this._entries[index].value;
      const computed = callback(normalized);
      const after = this._find(normalized);
      if (after >= 0) {
        this._entries[after].value = computed;
      } else {
        this._entries.push({ key: normalized, value: computed, active: true });
        this._size += 1;
      }
      return computed;
    }
    entries() {
      const self = this;
      return make_iter((function* () {
        let index = 0;
        while (index < self._entries.length) {
          const entry = self._entries[index];
          index += 1;
          if (entry.active) yield [entry.key, entry.value];
        }
      })());
    }
    keys() {
      const self = this;
      return make_iter((function* () {
        let index = 0;
        while (index < self._entries.length) {
          const entry = self._entries[index];
          index += 1;
          if (entry.active) yield entry.key;
        }
      })());
    }
    values() {
      const self = this;
      return make_iter((function* () {
        let index = 0;
        while (index < self._entries.length) {
          const entry = self._entries[index];
          index += 1;
          if (entry.active) yield entry.value;
        }
      })());
    }
    iterator() { return this.entries(); }
    [g.Symbol.iterator]() { return this.entries(); }
    forEach(callback) {
      for (let index = 0; index < this._entries.length; index += 1) {
        const entry = this._entries[index];
        if (entry.active) callback(entry.value, entry.key, this);
      }
    }
    static groupBy(items, callback) {
      const map = new TSPMap();
      let index = 0n;
      for (const value of %iter%(items)) {
        const key = callback(value, index);
        const group = map.get(key);
        if (group === undefined) {
          const created = [];
          created[0] = value;
          map.set(key, created);
        } else {
          group[group.length] = value;
        }
        index += 1n;
      }
      return map;
    }
  }
  define_ifaces(TSPMap.prototype, [
    "Iterable", "ReadonlyMap", "ReadonlySetLike", "Equatable", "Cloneable"
  ]);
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
  const ordering_sign = (order) => {
    if (order === 0 || order === 0n) return -1;
    if (order === 1 || order === 1n) return 0;
    if (order === 2 || order === 2n) return 1;
    %trap%("comparator must return a valid Ordering");
  };
  const natural_compare = (left, right) => {
    if (left === right) return 0;
    const leftKind = typeof left;
    const rightKind = typeof right;
    if (leftKind === "bigint" && rightKind === "bigint") {
      return left < right ? -1 : left > right ? 1 : 0;
    }
    if (leftKind === "number" && rightKind === "number") {
      if (left < right) return -1;
      if (left > right) return 1;
      return 0;
    }
    if (leftKind === "string" && rightKind === "string") {
      return left < right ? -1 : left > right ? 1 : 0;
    }
    if ((leftKind === "object" || leftKind === "function") &&
        %iface_has%(left, "Comparable") && typeof left.compareTo === "function") {
      return ordering_sign(left.compareTo(right));
    }
    %trap%("sort without a comparator requires Comparable elements");
  };
  const search_same_value_zero = (left, right) => {
    if (typeof left === "number" && typeof right === "number") {
      if (left !== left && right !== right) return true;
    }
    return tsp_eq(left, right);
  };
  const normalize_search_start = (value, length, hasValue) => {
    if (!hasValue || value === void 0) return 0;
    let index = asNumber(value);
    if (g.Number.isNaN(index)) index = 0;
    else if (index === g.Number.POSITIVE_INFINITY) return length;
    else if (index === g.Number.NEGATIVE_INFINITY) return 0;
    else index = g.Math.trunc(index);
    if (index >= 0) return index;
    return g.Math.max(length + index, 0);
  };
  const normalize_search_end = (value, length, hasValue) => {
    if (!hasValue || value === void 0) return length - 1;
    let index = asNumber(value);
    if (g.Number.isNaN(index)) index = 0;
    else if (index === g.Number.POSITIVE_INFINITY) return length - 1;
    else if (index === g.Number.NEGATIVE_INFINITY) return -1;
    else index = g.Math.trunc(index);
    if (index >= 0) return g.Math.min(index, length - 1);
    return length + index;
  };
  const array_first_index = (array, value, fromIndex) => {
    const length = array.length;
    let index = normalize_search_start(fromIndex, length, fromIndex !== void 0);
    while (index < length) {
      if (index in array && tsp_eq(array[index], value)) return g.BigInt(index);
      index += 1;
    }
    return -1n;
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
  const nativeStringNormalize = g.String.prototype.normalize;
  const nativeStringIsWellFormed = g.String.prototype.isWellFormed;
  const nativeStringToWellFormed = g.String.prototype.toWellFormed;
  const nativeStringSearch = g.String.prototype.search;
  const nativeStringSplit = g.String.prototype.split;
  const nativeStringSlice = g.String.prototype.slice;
  const nativeStringSubstring = g.String.prototype.substring;
  const nativeStringAt = g.String.prototype.at;
  const nativeStringRepeat = g.String.prototype.repeat;
  const nativeArrayAt = g.Array.prototype.at;
  const nativeArraySlice = g.Array.prototype.slice;
  const nativeArrayPush = g.Array.prototype.push;
  const nativeArrayUnshift = g.Array.prototype.unshift;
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
  const nativeArrayMap = g.Array.prototype.map;
  const nativeArrayFilter = g.Array.prototype.filter;
  const nativeArrayForEach = g.Array.prototype.forEach;
  const nativeArraySome = g.Array.prototype.some;
  const nativeArrayEvery = g.Array.prototype.every;
  const nativeArrayFind = g.Array.prototype.find;
  const nativeArrayFindIndex = g.Array.prototype.findIndex;
  const nativeArrayFindLast = g.Array.prototype.findLast;
  const nativeArrayFindLastIndex = g.Array.prototype.findLastIndex;
  const nativeArrayFlatMap = g.Array.prototype.flatMap;
  const nativeArrayReduce = g.Array.prototype.reduce;
  const nativeArrayReduceRight = g.Array.prototype.reduceRight;
  const nativeArrayEntries = g.Array.prototype.entries;
  const nativeArrayKeys = g.Array.prototype.keys;
  const nativeArrayValues = g.Array.prototype.values;
  const nativeArrayIterator = g.Array.prototype[g.Symbol.iterator];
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
  replace(g.String.prototype, "normalize", function (form) {
    return nativeStringNormalize.call(this, form);
  });
  replace(g.String.prototype, "isWellFormed", function () {
    return nativeStringIsWellFormed.call(this);
  });
  replace(g.String.prototype, "toWellFormed", function () {
    return nativeStringToWellFormed.call(this);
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
  replace(g.Array.prototype, "push", function (...items) {
    return g.BigInt(nativeArrayPush.apply(this, items));
  });
  replace(g.Array.prototype, "unshift", function (...items) {
    return g.BigInt(nativeArrayUnshift.apply(this, items));
  });
  replace(g.Array, "from", function (items, mapper) {
    if (items === null || items === undefined) {
      %trap%("Array.from requires an iterable or indexed source");
    }
    const hasMapper = typeof mapper === "function";
    const limit = 4294967295;
    const append = (out, value) => {
      if (out.length >= limit) throw new g.Error("array length limit exceeded");
      out[out.length] = value;
    };
    const is_promise = (value) => value instanceof BasePromise;
    const settle = async (value) =>
      is_promise(value) ? (await await_value(value)).value : value;
    const read_length = (source) => {
      const raw = source.length;
      if (typeof raw === "bigint") {
        if (raw < 0n || raw > 4294967295n) %trap%("invalid array source length");
        return Number(raw);
      }
      if (typeof raw === "number") {
        if (!g.Number.isFinite(raw) || raw < 0 || g.Math.trunc(raw) !== raw) {
          %trap%("invalid array source length");
        }
        if (raw > limit) %trap%("invalid array source length");
        return raw;
      }
      %trap%("invalid array source length");
    };

    let cursor = null;
    let sourceAsync = false;
    let indexed = null;
    let indexedLength = 0;
    let position = 0;
    let kind = "";

    if (typeof items === "string") {
      kind = "string";
    } else if (g.Array.isArray(items)) {
      kind = "array";
    } else {
      const itemKind = typeof items;
      if (itemKind !== "object" && itemKind !== "function") {
        %trap%("Array.from requires an iterable or indexed source");
      }
      if (typeof items.iterator === "function") {
        kind = "cursor";
        cursor = items.iterator();
        if (cursor === null || cursor === undefined) {
          %trap%("iterator() did not return an iterator");
        }
        sourceAsync = items.__tsp_async === true || cursor.__tsp_async === true;
      } else if (typeof items.next === "function") {
        kind = "cursor";
        cursor = items;
        sourceAsync = items.__tsp_async === true;
      } else if (
        g.Symbol.asyncIterator !== undefined &&
        typeof items[g.Symbol.asyncIterator] === "function"
      ) {
        kind = "cursor";
        cursor = items[g.Symbol.asyncIterator]();
        if (cursor === null || cursor === undefined) {
          %trap%("Symbol.asyncIterator() did not return an iterator");
        }
        sourceAsync = true;
      } else if (
        g.Symbol.iterator !== undefined &&
        typeof items[g.Symbol.iterator] === "function"
      ) {
        kind = "cursor";
        cursor = items[g.Symbol.iterator]();
        if (cursor === null || cursor === undefined) {
          %trap%("Symbol.iterator() did not return an iterator");
        }
      } else if (
        typeof items.get === "function" ||
        typeof items.length === "bigint" ||
        typeof items.length === "number"
      ) {
        kind = "indexed";
        indexed = items;
        indexedLength = read_length(items);
      } else {
        %trap%("Array.from requires an iterable or indexed source");
      }
    }

    const next_raw = () => {
      if (kind === "string") {
        if (position >= items.length) return { done: true, value: void 0 };
        const codePoint = items.codePointAt(position);
        const character = g.String.fromCodePoint(codePoint);
        position += codePoint > 0xffff ? 2 : 1;
        return { done: false, value: character };
      }
      if (kind === "array") {
        if (position >= items.length) return { done: true, value: void 0 };
        const value = items[position];
        position += 1;
        return { done: false, value };
      }
      if (kind === "indexed") {
        if (position >= indexedLength) return { done: true, value: void 0 };
        const at = position;
        position += 1;
        if (typeof indexed.get === "function") {
          return { done: false, value: indexed.get(g.BigInt(at)) };
        }
        return { done: false, value: indexed[at] };
      }
      return cursor.next();
    };

    const release = async (wait) => {
      if (cursor === null || cursor === undefined) return;
      let released;
      if (typeof cursor.dispose === "function") released = cursor.dispose();
      else if (typeof cursor.return === "function") released = cursor.return();
      else return;
      if (wait && is_promise(released)) await await_value(released);
    };

    const release_sync = () => {
      if (cursor === null || cursor === undefined) return;
      if (typeof cursor.dispose === "function") cursor.dispose();
      else if (typeof cursor.return === "function") cursor.return();
    };

    const collect_async = (out, indexRef, pending) => new TSPPromise((resolve, reject) => {
      let exhausted = false;
      const sendError = (error) => {
        if (%is_trap%(error)) {
          g.setTimeout(() => { throw error; }, 0);
        } else {
          reject(error);
        }
      };
      const run = async () => {
        let nextPending = pending;
        try {
          while (true) {
            if (nextPending && nextPending.kind === "mapped") {
              const mapped = (await await_value(nextPending.promise)).value;
              nextPending = undefined;
              append(out, mapped);
              indexRef.value += 1n;
              continue;
            }
            let step;
            if (nextPending && nextPending.kind === "step") {
              step = read_step((await await_value(nextPending.promise)).value);
              nextPending = undefined;
              sourceAsync = true;
            } else if (sourceAsync) {
              step = read_step((await await_value(next_raw())).value);
            } else {
              const raw = next_raw();
              if (is_promise(raw)) {
                step = read_step((await await_value(raw)).value);
                sourceAsync = true;
              } else {
                step = read_step(raw);
              }
            }
            if (step.done) {
              exhausted = true;
              break;
            }
            let value = step.value;
            if (sourceAsync) value = await settle(value);
            let mapped = value;
            if (hasMapper) {
              const result = mapper(value, indexRef.value);
              mapped = is_promise(result) ? (await await_value(result)).value : result;
            }
            append(out, mapped);
            indexRef.value += 1n;
          }
          resolve(out);
        } catch (error) {
          if (!exhausted && cursor !== null && cursor !== undefined) {
            try {
              await release(true);
            } catch (releaseError) {
              sendError(releaseError);
              return;
            }
          }
          sendError(error);
        }
      };
      run().catch((error) => sendError(error));
    });

    const out = [];
    const indexRef = { value: 0n };
    while (true) {
      let raw;
      let step;
      try {
        raw = next_raw();
        if (is_promise(raw)) {
          return collect_async(out, indexRef, { kind: "step", promise: raw });
        }
        step = read_step(raw);
      } catch (error) {
        try { release_sync(); } catch (_) {}
        throw error;
      }
      if (step.done) return out;
      let value = step.value;
      if (hasMapper) {
        let mapped;
        try {
          mapped = mapper(value, indexRef.value);
        } catch (error) {
          try { release_sync(); } catch (_) {}
          throw error;
        }
        if (is_promise(mapped)) {
          return collect_async(out, indexRef, { kind: "mapped", promise: mapped });
        }
        value = mapped;
      }
      try {
        append(out, value);
      } catch (error) {
        try { release_sync(); } catch (_) {}
        throw error;
      }
      indexRef.value += 1n;
    }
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
    if (depth === void 0) return nativeArrayFlat.call(this, g.Number.POSITIVE_INFINITY);
    const value = asNumber(depth);
    if (typeof value !== "number" || !g.Number.isInteger(value) || value < 0) {
      %trap%("flat depth must be a nonnegative Int");
    }
    return nativeArrayFlat.call(this, value);
  });
  replace(g.Array.prototype, "sort", function (compareFn) {
    if (typeof compareFn !== "function") {
      nativeArraySort.call(this, (left, right) => natural_compare(left, right));
    } else {
      nativeArraySort.call(this, (left, right) => ordering_sign(compareFn(left, right)));
    }
    return this;
  });
  replace(g.Array.prototype, "toSorted", function (compareFn) {
    const copy = nativeArraySlice.call(this, 0);
    if (typeof compareFn !== "function") {
      nativeArraySort.call(copy, (left, right) => natural_compare(left, right));
    } else {
      nativeArraySort.call(copy, (left, right) => ordering_sign(compareFn(left, right)));
    }
    return copy;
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
    const length = this.length;
    let index = normalize_search_start(fromIndex, length, fromIndex !== void 0);
    while (index < length) {
      if (index in this && search_same_value_zero(this[index], value)) return true;
      index += 1;
    }
    return false;
  });
  replace(g.Array.prototype, "indexOf", function (value, fromIndex) {
    return array_first_index(this, value, fromIndex);
  });
  replace(g.Array.prototype, "firstIndexOf", function (value, fromIndex) {
    return array_first_index(this, value, fromIndex);
  });
  replace(g.Array.prototype, "lastIndexOf", function (value, fromIndex) {
    const length = this.length;
    let index = normalize_search_end(fromIndex, length, fromIndex !== void 0);
    while (index >= 0) {
      if (index in this && tsp_eq(this[index], value)) return g.BigInt(index);
      index -= 1;
    }
    return -1n;
  });
  replace(g.Array.prototype, "clone", function () {
    return nativeArraySlice.call(this, 0);
  });
  replace(g.Array.prototype, "map", function (callback) {
    return nativeArrayMap.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "filter", function (callback) {
    return nativeArrayFilter.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "forEach", function (callback) {
    nativeArrayForEach.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "some", function (callback) {
    return nativeArraySome.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "every", function (callback) {
    return nativeArrayEvery.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "flatMap", function (callback) {
    return nativeArrayFlatMap.call(
      this,
      (value, index, array) => callback(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "find", function (predicate) {
    return nativeArrayFind.call(
      this,
      (value, index, array) => predicate(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "findIndex", function (predicate) {
    return g.BigInt(nativeArrayFindIndex.call(
      this,
      (value, index, array) => predicate(value, g.BigInt(index), array)
    ));
  });
  replace(g.Array.prototype, "findFirst", function (predicate) {
    return nativeArrayFind.call(
      this,
      (value, index, array) => predicate(value, g.BigInt(index), array)
    );
  });
  replace(g.Array.prototype, "findFirstIndex", function (predicate) {
    return g.BigInt(nativeArrayFindIndex.call(
      this,
      (value, index, array) => predicate(value, g.BigInt(index), array)
    ));
  });
  replace(g.Array.prototype, "findLast", function (predicate) {
    if (typeof nativeArrayFindLast === "function") {
      return nativeArrayFindLast.call(
        this,
        (value, index, array) => predicate(value, g.BigInt(index), array)
      );
    }
    for (let index = this.length - 1; index >= 0; index -= 1) {
      if (index in this && predicate(this[index], g.BigInt(index), this)) return this[index];
    }
    return void 0;
  });
  replace(g.Array.prototype, "findLastIndex", function (predicate) {
    if (typeof nativeArrayFindLastIndex === "function") {
      return g.BigInt(nativeArrayFindLastIndex.call(
        this,
        (value, index, array) => predicate(value, g.BigInt(index), array)
      ));
    }
    for (let index = this.length - 1; index >= 0; index -= 1) {
      if (index in this && predicate(this[index], g.BigInt(index), this)) return g.BigInt(index);
    }
    return -1n;
  });
  replace(g.Array.prototype, "reduce", function (callback, ...rest) {
    const length = this.length;
    let index = 0;
    let accumulator;
    let hasAccumulator = rest.length > 0;
    if (hasAccumulator) {
      accumulator = rest[0];
    } else {
      while (index < length) {
        if (index in this) {
          accumulator = this[index];
          index += 1;
          hasAccumulator = true;
          break;
        }
        index += 1;
      }
      if (!hasAccumulator) %trap%("reduce of empty array with no initial value");
    }
    while (index < length) {
      if (index in this) {
        accumulator = callback(accumulator, this[index], g.BigInt(index), this);
      }
      index += 1;
    }
    return accumulator;
  });
  replace(g.Array.prototype, "reduceRight", function (callback, ...rest) {
    const length = this.length;
    let index = length - 1;
    let accumulator;
    let hasAccumulator = rest.length > 0;
    if (hasAccumulator) {
      accumulator = rest[0];
    } else {
      while (index >= 0) {
        if (index in this) {
          accumulator = this[index];
          index -= 1;
          hasAccumulator = true;
          break;
        }
        index -= 1;
      }
      if (!hasAccumulator) %trap%("reduceRight of empty array with no initial value");
    }
    while (index >= 0) {
      if (index in this) {
        accumulator = callback(accumulator, this[index], g.BigInt(index), this);
      }
      index -= 1;
    }
    return accumulator;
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
  replace(g.Array.prototype, "iterator", function () {
    return make_iter(nativeArrayIterator.call(this));
  });
  replace(g.Array.prototype, "values", function () {
    return make_iter(nativeArrayIterator.call(this));
  });
  replace(g.Array.prototype, "entries", function () {
    const self = this;
    return make_iter((function* () {
      for (let index = 0; index < self.length; index += 1) {
        yield [g.BigInt(index), self[index]];
      }
    })());
  });
  replace(g.Array.prototype, "keys", function () {
    const self = this;
    return make_iter((function* () {
      for (let index = 0; index < self.length; index += 1) {
        yield g.BigInt(index);
      }
    })());
  });
  const map_entries = g.Map.prototype.entries;
  const map_keys = g.Map.prototype.keys;
  const map_values = g.Map.prototype.values;
  replace(g.Map.prototype, "iterator", function () { return make_iter(map_entries.call(this)); });
  replace(g.Map.prototype, "entries", function () { return make_iter(map_entries.call(this)); });
  replace(g.Map.prototype, "keys", function () { return make_iter(map_keys.call(this)); });
  replace(g.Map.prototype, "values", function () { return make_iter(map_values.call(this)); });
  const set_values = g.Set.prototype.values;
  replace(g.Set.prototype, "iterator", function () { return make_iter(set_values.call(this)); });
  replace(g.Set.prototype, "values", function () { return make_iter(set_values.call(this)); });
  replace(g.Set.prototype, "keys", function () { return make_iter(set_values.call(this)); });
  replace(g.Set.prototype, "entries", function () {
    const self = this;
    return make_iter((function* () {
      for (const value of set_values.call(self)) yield [value, value];
    })());
  });
  const tag = (target, names) => {
    if (target && !target[%ifaces%]) {
      g.Object.defineProperty(target, %ifaces%, { value: new g.Set(names), configurable: true });
    }
  };
  tag(g.Array.prototype, [
    "Iterable", "IndexReadable", "IndexWritable", "ReadonlyArray", "Equatable", "Cloneable"
  ]);
  tag(g.Map.prototype, ["Iterable", "ReadonlyMap", "ReadonlySetLike", "Equatable", "Cloneable"]);
  tag(g.Set.prototype, ["Iterable", "ReadonlySet", "ReadonlySetLike", "Equatable", "Cloneable"]);
  tag(g.String.prototype, ["Equatable", "Comparable", "Iterable", "IndexReadable"]);
  const raise_trap = (error) => {
    if (%is_trap%(error)) {
      g.setTimeout(() => { throw error; }, 0);
      return true;
    }
    return false;
  };
  const SRS = g.Object.freeze({
    Fulfilled: %variant%("Promise.SettledResult", "Fulfilled", ["value"]),
    Rejected: %variant%("Promise.SettledResult", "Rejected", ["reason"]),
  });
  const SettleMode = g.Object.freeze({ FailFast: 0n, AllSettled: 1n });
  const to_array = (values) => {
    if (typeof values === "string") return g.Array.from(values);
    if (g.Array.isArray(values)) return values.slice();
    const out = [];
    for (const value of %iter%(values)) out.push(value);
    return out;
  };
  class TSPPromise extends BasePromise {
    constructor(executor) {
      let locked = false;
      let self;
      super((resolve, reject) => {
        const settle_reject = (reason) => {
          if (locked) return;
          locked = true;
          reject(reason);
        };
        const settle_resolve = (value) => {
          if (locked) return;
          locked = true;
          if (self !== void 0 && value === self) {
            %trap%("a promise cannot resolve to itself");
          }
          if (value instanceof BasePromise) {
            baseThen.call(value, (internal) => {
              resolve(ensure_boxed(internal));
            }, (reason) => {
              reject(reason);
            });
            return;
          }
          resolve(box_value(value));
        };
        try {
          executor(settle_resolve, settle_reject);
        } catch (error) {
          if (%is_trap%(error)) throw error;
          settle_reject(error);
        }
      });
      self = this;
    }
    static resolve(value) {
      if (value instanceof TSPPromise) return value;
      return new TSPPromise((resolve) => { resolve(value); });
    }
    static reject(reason) {
      return new TSPPromise((_, reject) => { reject(reason); });
    }
    then(onFulfilled, onRejected) {
      return new TSPPromise((resolve, reject) => {
        baseThen.call(this, (internal) => {
          const value = unbox_value(internal);
          if (typeof onFulfilled !== "function") {
            resolve(value);
            return;
          }
          let result;
          try {
            result = onFulfilled(value);
            resolve(result);
          } catch (error) {
            if (raise_trap(error)) return;
            reject(error);
          }
        }, (reason) => {
          if (typeof onRejected !== "function") {
            reject(reason);
            return;
          }
          let result;
          try {
            result = onRejected(reason);
            resolve(result);
          } catch (error) {
            if (raise_trap(error)) return;
            reject(error);
          }
        });
      });
    }
    catch(onRejected) {
      return this.then(void 0, onRejected);
    }
    finally(onFinally) {
      if (typeof onFinally !== "function") {
        return this.then();
      }
      return new TSPPromise((resolve, reject) => {
        baseThen.call(this, (internal) => {
          const value = unbox_value(internal);
          let cleanup;
          try {
            cleanup = onFinally();
          } catch (error) {
            if (raise_trap(error)) return;
            reject(error);
            return;
          }
          if (cleanup instanceof BasePromise) {
            baseThen.call(cleanup, () => resolve(value), (reason) => reject(reason));
          } else {
            resolve(value);
          }
        }, (reason) => {
          let cleanup;
          try {
            cleanup = onFinally();
          } catch (error) {
            if (raise_trap(error)) return;
            reject(error);
            return;
          }
          if (cleanup instanceof BasePromise) {
            baseThen.call(cleanup, () => reject(reason), (cleanupReason) => reject(cleanupReason));
          } else {
            reject(reason);
          }
        });
      });
    }
    static all(values, mode) {
      const items = to_array(values);
      if (mode === SettleMode.AllSettled) {
        return new TSPPromise((resolve) => {
          if (items.length === 0) {
            resolve([]);
            return;
          }
          const results = [];
          let remaining = items.length;
          const settle = (index, result) => {
            results[index] = result;
            remaining -= 1;
            if (remaining === 0) resolve(results);
          };
          for (let index = 0; index < items.length; index += 1) {
            TSPPromise.resolve(items[index]).then(
              (value) => settle(index, SRS.Fulfilled(value)),
              (reason) => settle(index, SRS.Rejected(reason)),
            );
          }
        });
      }
      return new TSPPromise((resolve, reject) => {
        if (items.length === 0) {
          resolve([]);
          return;
        }
        const results = [];
        let remaining = items.length;
        let failed = false;
        for (let index = 0; index < items.length; index += 1) {
          TSPPromise.resolve(items[index]).then(
            (value) => {
              if (failed) return;
              results[index] = value;
              remaining -= 1;
              if (remaining === 0) resolve(results);
            },
            (reason) => {
              if (failed) return;
              failed = true;
              reject(reason);
            },
          );
        }
      });
    }
    static race(values) {
      const items = to_array(values);
      return new TSPPromise((resolve, reject) => {
        if (items.length === 0) return;
        let settled = false;
        for (let index = 0; index < items.length; index += 1) {
          TSPPromise.resolve(items[index]).then(
            (value) => {
              if (settled) return;
              settled = true;
              resolve(value);
            },
            (reason) => {
              if (settled) return;
              settled = true;
              reject(reason);
            },
          );
        }
      });
    }
    static any(values) {
      const items = to_array(values);
      return new TSPPromise((resolve, reject) => {
        if (items.length === 0) {
          reject(new g.Error("All promises were rejected"));
          return;
        }
        let rejected = 0;
        let settled = false;
        for (let index = 0; index < items.length; index += 1) {
          TSPPromise.resolve(items[index]).then(
            (value) => {
              if (settled) return;
              settled = true;
              resolve(value);
            },
            () => {
              if (settled) return;
              rejected += 1;
              if (rejected === items.length) {
                settled = true;
                reject(new g.Error("All promises were rejected"));
              }
            },
          );
        }
      });
    }
    static withResolvers() {
      let resolve;
      let reject;
      const promise = new TSPPromise((res, rej) => { resolve = res; reject = rej; });
      return { promise, resolve, reject };
    }
  }
  TSPPromise.SettledResult = SRS;
  const require_delay = (milliseconds) => {
    if (typeof milliseconds === "bigint") {
      if (milliseconds < 0n) %trap%("milliseconds must be nonnegative");
      return Number(milliseconds);
    }
    if (typeof milliseconds === "number") {
      if (!g.Number.isFinite(milliseconds) || milliseconds < 0) {
        %trap%("milliseconds must be nonnegative");
      }
      return milliseconds;
    }
    %trap%("milliseconds must be an Int");
  };
  const abort_reason = (signal) => {
    const reason = signal.reason;
    return reason !== void 0 ? reason : new g.Error("Aborted");
  };
  class TSPAbortSignal {
    constructor() {
      this._aborted = false;
      this._reason = void 0;
      this._listeners = [];
    }
    get aborted() { return this._aborted; }
    get reason() { return this._reason; }
    _abort(reason) {
      if (this._aborted) return;
      this._aborted = true;
      this._reason = reason;
      const listeners = this._listeners;
      this._listeners = [];
      for (const listener of listeners) listener(reason);
    }
    onAbort(listener) {
      if (typeof listener !== "function") {
        %trap%("AbortSignal.onAbort requires a listener");
      }
      if (this._aborted) {
        listener(this._reason);
        return { dispose() {} };
      }
      const signal = this;
      const entry = (reason) => listener(reason);
      signal._listeners.push(entry);
      let active = true;
      return {
        dispose() {
          if (!active) return;
          active = false;
          const index = signal._listeners.indexOf(entry);
          if (index >= 0) signal._listeners.splice(index, 1);
        },
      };
    }
    waitAborted() {
      if (this._aborted) return TSPPromise.resolve(this._reason);
      const signal = this;
      return new TSPPromise((resolve) => {
        signal.onAbort((reason) => resolve(reason));
      });
    }
    static abort(reason) {
      const signal = new TSPAbortSignal();
      signal._abort(reason);
      return signal;
    }
    static timeout(milliseconds) {
      const delay = require_delay(milliseconds);
      const signal = new TSPAbortSignal();
      g.setTimeout(() => {
        signal._abort(new g.Error("The operation was aborted due to timeout"));
      }, delay);
      return signal;
    }
    static any(signals) {
      const combined = new TSPAbortSignal();
      const subscriptions = [];
      let settled = false;
      const release = () => {
        for (const subscription of subscriptions) subscription.dispose();
        subscriptions.length = 0;
      };
      for (const signal of %iter%(signals)) {
        if (settled) break;
        if (signal.aborted) {
          settled = true;
          release();
          combined._abort(signal.reason);
          break;
        }
        subscriptions.push(signal.onAbort((reason) => {
          if (settled) return;
          settled = true;
          release();
          combined._abort(reason);
        }));
      }
      return combined;
    }
  }
  class TSPAbortController {
    constructor() {
      this._signal = new TSPAbortSignal();
    }
    get signal() { return this._signal; }
    abort(reason) { this._signal._abort(reason); }
    dispose() { this._signal._abort(void 0); }
  }
  define_ifaces(TSPAbortController.prototype, ["Disposable"]);
  class TSPTimer {
    constructor(delay, action) {
      this._delay = delay;
      this._action = action;
      this._handle = null;
      this._active = false;
      this._schedule(delay);
    }
    get active() { return this._active; }
    _schedule(delay) {
      this._clear();
      this._active = true;
      this._handle = g.setTimeout(() => {
        this._handle = null;
        this._active = false;
        this._action();
      }, delay);
    }
    _clear() {
      if (this._handle !== null) {
        g.clearTimeout(this._handle);
        this._handle = null;
      }
    }
    dispose() {
      this._clear();
      this._active = false;
    }
    reset(milliseconds) {
      let delay;
      if (milliseconds === void 0) {
        delay = this._delay;
      } else {
        delay = require_delay(milliseconds);
        this._delay = delay;
      }
      this._schedule(delay);
    }
    static sleep(milliseconds, signal) {
      const delay = require_delay(milliseconds);
      if (signal === void 0) {
        return new TSPPromise((resolve) => {
          g.setTimeout(() => resolve(void 0), delay);
        });
      }
      return new TSPPromise((resolve, reject) => {
        let done = false;
        let handle = null;
        let registration = null;
        const cleanup = () => {
          if (handle !== null) {
            g.clearTimeout(handle);
            handle = null;
          }
          if (registration !== null) {
            registration.dispose();
            registration = null;
          }
        };
        if (signal.aborted) {
          reject(abort_reason(signal));
          return;
        }
        handle = g.setTimeout(() => {
          if (done) return;
          done = true;
          cleanup();
          resolve(void 0);
        }, delay);
        registration = signal.onAbort((reason) => {
          if (done) return;
          done = true;
          cleanup();
          reject(reason !== void 0 ? reason : new g.Error("Aborted"));
        });
      });
    }
    static timeout(milliseconds, second) {
      const delay = require_delay(milliseconds);
      if (typeof second === "function") {
        return new TSPTimer(delay, () => second());
      }
      const task = second;
      return new TSPPromise((resolve, reject) => {
        let settled = false;
        const timer = new TSPTimer(delay, () => {
          if (settled) return;
          settled = true;
          reject(new g.Error("Operation timed out"));
        });
        TSPPromise.resolve(task).then(
          (value) => {
            if (settled) return;
            settled = true;
            timer.dispose();
            resolve(value);
          },
          (reason) => {
            if (settled) return;
            settled = true;
            timer.dispose();
            reject(reason);
          },
        );
      });
    }
    static interval(milliseconds, signal) {
      const delay = require_delay(milliseconds);
      let disposed = false;
      let handle = null;
      let count = 0n;
      const waiters = [];
      let registration = null;
      const clear_timer = () => {
        if (handle !== null) {
          g.clearTimeout(handle);
          handle = null;
        }
      };
      const cleanup = () => {
        clear_timer();
        if (registration !== null) {
          registration.dispose();
          registration = null;
        }
      };
      const reject_waiters = (error) => {
        while (waiters.length > 0) {
          const waiter = waiters.shift();
          waiter.reject(error);
        }
      };
      const resolve_waiters = () => {
        while (waiters.length > 0) {
          const waiter = waiters.shift();
          waiter.resolve(%iterator_result%.Done(void 0));
        }
      };
      const dispose = () => {
        if (disposed) return;
        disposed = true;
        cleanup();
        resolve_waiters();
      };
      const schedule = () => {
        if (disposed) return;
        clear_timer();
        handle = g.setTimeout(() => {
          handle = null;
          if (disposed) return;
          if (signal !== void 0 && signal.aborted) {
            disposed = true;
            cleanup();
            reject_waiters(abort_reason(signal));
            return;
          }
          if (waiters.length > 0) {
            const waiter = waiters.shift();
            const tick = count;
            count += 1n;
            waiter.resolve(%iterator_result%.Yield(tick));
          }
        }, delay);
      };
      const next = () => {
        if (signal !== void 0 && signal.aborted) {
          disposed = true;
          cleanup();
          return TSPPromise.reject(abort_reason(signal));
        }
        if (disposed) {
          return TSPPromise.resolve(%iterator_result%.Done(void 0));
        }
        return new TSPPromise((resolve, reject) => {
          waiters.push({ resolve, reject });
          if (handle === null) schedule();
        });
      };
      if (signal !== void 0) {
        if (signal.aborted) {
          disposed = true;
        } else {
          registration = signal.onAbort(() => {
            if (disposed) return;
            disposed = true;
            cleanup();
            reject_waiters(abort_reason(signal));
          });
        }
      }
      const iterator = {
        next,
        dispose,
        iterator() { return iterator; },
      };
      return iterator;
    }
  }
  define_ifaces(TSPTimer.prototype, ["Disposable"]);
  const TSPMathModule = (() => {
    const sumPrecise = (items) => {
      let hasNaN = false;
      let hasPositiveInfinity = false;
      let hasNegativeInfinity = false;
      let sawValue = false;
      let onlyNegativeZero = true;
      let total = 0n;
      const view = new g.DataView(new g.ArrayBuffer(8));
      for (const raw of %iter%(items)) {
        const value = typeof raw === "bigint" ? g.Number(raw) : raw;
        sawValue = true;
        if (g.Number.isNaN(value)) {
          hasNaN = true;
          continue;
        }
        if (value === g.Number.POSITIVE_INFINITY) {
          hasPositiveInfinity = true;
          continue;
        }
        if (value === g.Number.NEGATIVE_INFINITY) {
          hasNegativeInfinity = true;
          continue;
        }
        if (value === 0) {
          if (!g.Object.is(value, -0)) onlyNegativeZero = false;
          continue;
        }
        onlyNegativeZero = false;
        view.setFloat64(0, value, true);
        const bits = view.getBigUint64(0, true);
        const exponentBits = g.Number((bits >> 52n) & 0x7ffn);
        const fraction = bits & ((1n << 52n) - 1n);
        const negative = (bits & (1n << 63n)) !== 0n;
        const magnitude = exponentBits === 0
          ? fraction
          : ((1n << 52n) | fraction) << g.BigInt(exponentBits - 1);
        total += negative ? -magnitude : magnitude;
      }
      if (hasNaN || (hasPositiveInfinity && hasNegativeInfinity)) return g.Number.NaN;
      if (hasPositiveInfinity) return g.Number.POSITIVE_INFINITY;
      if (hasNegativeInfinity) return g.Number.NEGATIVE_INFINITY;
      if (total === 0n) {
        if (!sawValue || onlyNegativeZero) return -0;
        return 0;
      }
      const negative = total < 0n;
      let magnitude = negative ? -total : total;
      let shift = 0;
      const bitLength = magnitude.toString(2).length;
      if (bitLength > 53) {
        shift = bitLength - 53;
        const roundedShift = g.BigInt(shift);
        let rounded = magnitude >> roundedShift;
        const remainder = magnitude & ((1n << roundedShift) - 1n);
        const halfway = 1n << g.BigInt(shift - 1);
        if (remainder > halfway || (remainder === halfway && (rounded & 1n) === 1n)) {
          rounded += 1n;
        }
        if (rounded === (1n << 53n)) {
          rounded >>= 1n;
          shift += 1;
        }
        magnitude = rounded;
      }
      const result = g.Number(magnitude) * g.Math.pow(2, shift - 1074);
      return negative ? -result : result;
    };
    const randomInteger = (minimum, maximum) => {
      if (minimum > maximum) %trap%("random minimum must not exceed maximum");
      const span = maximum - minimum + 1n;
      if (span === 1n) return minimum;
      let width = 0;
      let remaining = span - 1n;
      while (remaining > 0n) {
        width += 1;
        remaining >>= 1n;
      }
      const byteCount = g.Math.ceil(width / 8);
      const limit = 1n << g.BigInt(width);
      const accepted = limit - (limit % span);
      while (true) {
        let value = 0n;
        if (g.crypto && typeof g.crypto.getRandomValues === "function") {
          const bytes = new g.Uint8Array(byteCount);
          g.crypto.getRandomValues(bytes);
          for (let index = 0; index < byteCount; index += 1) {
            value |= g.BigInt(bytes[index]) << g.BigInt(index * 8);
          }
        } else {
          for (let index = 0; index < width; index += 1) {
            if (g.Math.random() < 0.5) value |= 1n << g.BigInt(index);
          }
        }
        if (value < accepted) return minimum + (value % span);
      }
    };
    return {
      getEulerNumber() { return g.Math.E; },
      getPi() { return g.Math.PI; },
      getNaturalLogarithmOf2() { return g.Math.LN2; },
      getNaturalLogarithmOf10() { return g.Math.LN10; },
      getLogarithm2OfE() { return g.Math.LOG2E; },
      getLogarithm10OfE() { return g.Math.LOG10E; },
      getSquareRootOf2() { return g.Math.SQRT2; },
      getSquareRootOfHalf() { return g.Math.SQRT1_2; },
      absolute(value) {
        if (typeof value === "bigint") {
          if (value === %int%.MIN) %trap%("integer overflow");
          return value < 0n ? -value : value;
        }
        return g.Math.abs(value);
      },
      sign(value) {
        if (typeof value === "bigint") {
          if (value < 0n) return -1n;
          if (value > 0n) return 1n;
          return 0n;
        }
        return g.Math.sign(value);
      },
      minimum(...values) {
        if (values.length === 0) return g.Number.POSITIVE_INFINITY;
        if (typeof values[0] === "bigint") {
          let result = values[0];
          for (let index = 1; index < values.length; index += 1) {
            if (values[index] < result) result = values[index];
          }
          return result;
        }
        return g.Math.min(...values);
      },
      maximum(...values) {
        if (values.length === 0) return g.Number.NEGATIVE_INFINITY;
        if (typeof values[0] === "bigint") {
          let result = values[0];
          for (let index = 1; index < values.length; index += 1) {
            if (values[index] > result) result = values[index];
          }
          return result;
        }
        return g.Math.max(...values);
      },
      clamp(value, minimum, maximum) {
        if (minimum > maximum) %trap%("clamp minimum must not exceed maximum");
        if (typeof value === "bigint") {
          if (value < minimum) return minimum;
          if (value > maximum) return maximum;
          return value;
        }
        return g.Math.min(g.Math.max(value, minimum), maximum);
      },
      ceiling(value) { return g.Math.ceil(value); },
      floor(value) { return g.Math.floor(value); },
      round(value) { return g.Math.round(value); },
      truncate(value) { return g.Math.trunc(value); },
      power(base, exponent) { return g.Math.pow(base, exponent); },
      squareRoot(value) { return g.Math.sqrt(value); },
      cubeRoot(value) { return g.Math.cbrt(value); },
      hypotenuse(...values) { return g.Math.hypot(...values); },
      sumPrecise,
      exponential(value) { return g.Math.exp(value); },
      exponentialMinusOne(value) { return g.Math.expm1(value); },
      naturalLogarithm(value) { return g.Math.log(value); },
      naturalLogarithmOnePlus(value) { return g.Math.log1p(value); },
      logarithm2(value) { return g.Math.log2(value); },
      logarithm10(value) { return g.Math.log10(value); },
      sine(value) { return g.Math.sin(value); },
      cosine(value) { return g.Math.cos(value); },
      tangent(value) { return g.Math.tan(value); },
      arcSine(value) { return g.Math.asin(value); },
      arcCosine(value) { return g.Math.acos(value); },
      arcTangent(value) { return g.Math.atan(value); },
      arcTangent2(y, x) { return g.Math.atan2(y, x); },
      hyperbolicSine(value) { return g.Math.sinh(value); },
      hyperbolicCosine(value) { return g.Math.cosh(value); },
      hyperbolicTangent(value) { return g.Math.tanh(value); },
      inverseHyperbolicSine(value) { return g.Math.asinh(value); },
      inverseHyperbolicCosine(value) { return g.Math.acosh(value); },
      inverseHyperbolicTangent(value) { return g.Math.atanh(value); },
      random(minimum, maximum) {
        if (minimum === void 0) return g.Math.random();
        return randomInteger(minimum, maximum);
      },
    };
  })();
  const TSPTimeModule = (() => {
    const MONTH = g.Object.freeze({
      January: 1n, February: 2n, March: 3n, April: 4n,
      May: 5n, June: 6n, July: 7n, August: 8n,
      September: 9n, October: 10n, November: 11n, December: 12n,
    });
    const WEEKDAY = g.Object.freeze({
      Monday: 1n, Tuesday: 2n, Wednesday: 3n, Thursday: 4n,
      Friday: 5n, Saturday: 6n, Sunday: 7n,
    });
    const DAY_MS = 86400000n;
    const floorDiv = (left, right) => {
      let quotient = left / right;
      const remainder = left % right;
      if (remainder !== 0n && ((remainder < 0n) !== (right < 0n))) quotient -= 1n;
      return quotient;
    };
    const floorMod = (left, right) => {
      let remainder = left % right;
      if (remainder !== 0n && ((remainder < 0n) !== (right < 0n))) remainder += right;
      return remainder;
    };
    const isLeapYear = (year) =>
      floorMod(year, 4n) === 0n &&
      (floorMod(year, 100n) !== 0n || floorMod(year, 400n) === 0n);
    const daysInMonth = (year, month) => {
      if (month === 2n) return isLeapYear(year) ? 29n : 28n;
      if (month === 4n || month === 6n || month === 9n || month === 11n) return 30n;
      return 31n;
    };
    const daysFromCivil = (year, month, day) => {
      const shiftedYear = year - (month <= 2n ? 1n : 0n);
      const era = floorDiv(shiftedYear, 400n);
      const yearOfEra = shiftedYear - era * 400n;
      const shiftedMonth = month + (month > 2n ? -3n : 9n);
      const dayOfYear = floorDiv(153n * shiftedMonth + 2n, 5n) + day - 1n;
      const dayOfEra =
        yearOfEra * 365n + floorDiv(yearOfEra, 4n) - floorDiv(yearOfEra, 100n) + dayOfYear;
      return era * 146097n + dayOfEra - 719468n;
    };
    const civilFromDays = (days) => {
      const shifted = days + 719468n;
      const era = floorDiv(shifted, 146097n);
      const dayOfEra = shifted - era * 146097n;
      const yearOfEra = floorDiv(
        dayOfEra - floorDiv(dayOfEra, 1460n) + floorDiv(dayOfEra, 36524n) -
          floorDiv(dayOfEra, 146096n),
        365n
      );
      let year = yearOfEra + era * 400n;
      const dayOfYear =
        dayOfEra - (365n * yearOfEra + floorDiv(yearOfEra, 4n) - floorDiv(yearOfEra, 100n));
      const shiftedMonth = floorDiv(5n * dayOfYear + 2n, 153n);
      const day = dayOfYear - floorDiv(153n * shiftedMonth + 2n, 5n) + 1n;
      const month = shiftedMonth + (shiftedMonth < 10n ? 3n : -9n);
      if (month <= 2n) year += 1n;
      return { year, month, day };
    };
    const partsFromTimestamp = (timestamp, offset) => {
      const wall = timestamp - offset * 60000n;
      const dayNumber = floorDiv(wall, DAY_MS);
      const timeOfDay = wall - dayNumber * DAY_MS;
      const hour = timeOfDay / 3600000n;
      const afterHour = timeOfDay - hour * 3600000n;
      const minute = afterHour / 60000n;
      const afterMinute = afterHour - minute * 60000n;
      const second = afterMinute / 1000n;
      const millisecond = afterMinute - second * 1000n;
      const civil = civilFromDays(dayNumber);
      return {
        year: civil.year,
        month: civil.month,
        day: civil.day,
        weekday: floorMod(dayNumber + 3n, 7n) + 1n,
        hour,
        minute,
        second,
        millisecond,
      };
    };
    const hostOffsetAt = (timestamp) => {
      const date = new g.Date(g.Number(timestamp));
      const offset = date.getTimezoneOffset();
      return g.Number.isFinite(offset) ? g.BigInt(offset) : 0n;
    };
    const resolveLocalOffset = (wall) => {
      let offset = hostOffsetAt(wall);
      for (let index = 0; index < 4; index += 1) {
        const candidate = wall + offset * 60000n;
        const next = hostOffsetAt(candidate);
        if (next === offset) return offset;
        offset = next;
      }
      return offset;
    };
    const requireInt = (value, name) => {
      if (typeof value !== "bigint") throw new g.Error(name + " must be an Int");
      return value;
    };
    const validateParts = (year, month, day, hour, minute, second, millisecond) => {
      requireInt(year, "year");
      requireInt(month, "month");
      requireInt(day, "day");
      requireInt(hour, "hour");
      requireInt(minute, "minute");
      requireInt(second, "second");
      requireInt(millisecond, "millisecond");
      if (month < 1n || month > 12n) throw new g.Error("month must be between 1 and 12");
      if (day < 1n || day > daysInMonth(year, month)) {
        throw new g.Error("day is outside the selected month");
      }
      if (hour < 0n || hour > 23n) throw new g.Error("hour must be between 0 and 23");
      if (minute < 0n || minute > 59n) throw new g.Error("minute must be between 0 and 59");
      if (second < 0n || second > 59n) throw new g.Error("second must be between 0 and 59");
      if (millisecond < 0n || millisecond > 999n) {
        throw new g.Error("millisecond must be between 0 and 999");
      }
    };
    const wallFromParts = (year, month, day, hour, minute, second, millisecond) => {
      validateParts(year, month, day, hour, minute, second, millisecond);
      return (
        daysFromCivil(year, month, day) * DAY_MS +
        hour * 3600000n +
        minute * 60000n +
        second * 1000n +
        millisecond
      );
    };
    const timestampInRange = (timestamp, message) => {
      if (timestamp < %int%.MIN || timestamp > %int%.MAX) {
        throw new g.Error(message);
      }
      return timestamp;
    };
    class TSPDate {
      constructor(timestamp, offset) {
        this._timestamp = timestamp;
        this._offset = offset;
        g.Object.freeze(this);
      }
      static now() {
        const timestamp = g.BigInt(g.Date.now());
        return new TSPDate(timestamp, hostOffsetAt(timestamp));
      }
      static utc() {
        return new TSPDate(g.BigInt(g.Date.now()), 0n);
      }
      static timestamp() {
        return g.BigInt(g.Date.now());
      }
      static fromTimestamp(milliseconds) {
        if (typeof milliseconds !== "bigint") %trap%("Date.fromTimestamp requires an Int");
        const timestamp = %int%.checked(milliseconds, "timestamp out of range");
        return new TSPDate(timestamp, hostOffsetAt(timestamp));
      }
      static parse(text) {
        const perform = () => {
          if (typeof text !== "string") throw new g.Error("Date.parse requires a String");
          const pattern = /^([+-]\d{6}|\d{4})-(\d{2})-(\d{2})(?:[Tt](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(?:([Zz])|([+-])(\d{2})(?::?(\d{2}))?)?)?$/;
          const match = pattern.exec(text);
          if (match === null) throw new g.Error("invalid ISO 8601 date-time");
          const year = g.BigInt(match[1]);
          const month = g.BigInt(match[2]);
          const day = g.BigInt(match[3]);
          const hour = match[4] === void 0 ? 0n : g.BigInt(match[4]);
          const minute = match[5] === void 0 ? 0n : g.BigInt(match[5]);
          const second = match[6] === void 0 ? 0n : g.BigInt(match[6]);
          let millisecond = 0n;
          if (match[7] !== void 0) {
            millisecond = g.BigInt((match[7] + "000").slice(0, 3));
          }
          const wall = wallFromParts(year, month, day, hour, minute, second, millisecond);
          let offset;
          if (match[8] !== void 0) {
            offset = 0n;
          } else if (match[9] !== void 0) {
            const offsetHour = g.BigInt(match[10]);
            const offsetMinute = match[11] === void 0 ? 0n : g.BigInt(match[11]);
            if (
              offsetHour > 14n || offsetMinute > 59n ||
              (offsetHour === 14n && offsetMinute !== 0n)
            ) {
              throw new g.Error("time zone offset is outside the legal range");
            }
            const isoOffset =
              (match[9] === "-" ? -1n : 1n) * (offsetHour * 60n + offsetMinute);
            offset = -isoOffset;
          } else {
            offset = resolveLocalOffset(wall);
          }
          const timestamp = timestampInRange(
            wall + offset * 60000n,
            "timestamp is outside the Int range"
          );
          return new TSPDate(timestamp, offset);
        };
        try {
          return TSPPromise.resolve(perform());
        } catch (error) {
          if (%is_trap%(error)) throw error;
          return TSPPromise.reject(
            error instanceof g.Error ? error : new g.Error("" + error)
          );
        }
      }
      static create(
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
        offsetMinutes
      ) {
        const perform = () => {
          const hourValue = hour === void 0 ? 0n : hour;
          const minuteValue = minute === void 0 ? 0n : minute;
          const secondValue = second === void 0 ? 0n : second;
          const millisecondValue = millisecond === void 0 ? 0n : millisecond;
          const wall = wallFromParts(
            year, month, day, hourValue, minuteValue, secondValue, millisecondValue
          );
          let offset;
          if (offsetMinutes === void 0) {
            offset = resolveLocalOffset(wall);
          } else {
            requireInt(offsetMinutes, "offsetMinutes");
            if (offsetMinutes < -840n || offsetMinutes > 840n) {
              throw new g.Error("offsetMinutes is outside the legal range");
            }
            offset = -offsetMinutes;
          }
          const timestamp = timestampInRange(
            wall + offset * 60000n,
            "timestamp is outside the Int range"
          );
          return new TSPDate(timestamp, offset);
        };
        try {
          return TSPPromise.resolve(perform());
        } catch (error) {
          if (%is_trap%(error)) throw error;
          return TSPPromise.reject(
            error instanceof g.Error ? error : new g.Error("" + error)
          );
        }
      }
      getTimestamp() { return this._timestamp; }
      getYear() { return partsFromTimestamp(this._timestamp, this._offset).year; }
      getMonth() { return partsFromTimestamp(this._timestamp, this._offset).month; }
      getDay() { return partsFromTimestamp(this._timestamp, this._offset).day; }
      getWeekday() { return partsFromTimestamp(this._timestamp, this._offset).weekday; }
      getHour() { return partsFromTimestamp(this._timestamp, this._offset).hour; }
      getMinute() { return partsFromTimestamp(this._timestamp, this._offset).minute; }
      getSecond() { return partsFromTimestamp(this._timestamp, this._offset).second; }
      getMillisecond() {
        return partsFromTimestamp(this._timestamp, this._offset).millisecond;
      }
      getTimezoneOffsetMinutes() { return this._offset; }
      toUtc() { return new TSPDate(this._timestamp, 0n); }
      toLocal() { return new TSPDate(this._timestamp, hostOffsetAt(this._timestamp)); }
      toIsoString() {
        const parts = partsFromTimestamp(this._timestamp, 0n);
        const pad = (value, width) => {
          let text = value.toString();
          while (text.length < width) text = "0" + text;
          return text;
        };
        let yearText;
        if (parts.year >= 0n && parts.year <= 9999n) {
          yearText = pad(parts.year, 4);
        } else if (parts.year < 0n) {
          yearText = "-" + pad(-parts.year, 6);
        } else {
          yearText = "+" + pad(parts.year, 6);
        }
        return (
          yearText + "-" + pad(parts.month, 2) + "-" + pad(parts.day, 2) +
          "T" + pad(parts.hour, 2) + ":" + pad(parts.minute, 2) + ":" +
          pad(parts.second, 2) + "." + pad(parts.millisecond, 3) + "Z"
        );
      }
      addMilliseconds(milliseconds) {
        return new TSPDate(
          %int%.checked(this._timestamp + milliseconds, "integer overflow"),
          this._offset
        );
      }
      _derive(year, month, day, hour, minute, second, millisecond) {
        try {
          const wall = wallFromParts(year, month, day, hour, minute, second, millisecond);
          const timestamp = timestampInRange(
            wall + this._offset * 60000n,
            "timestamp is outside the Int range"
          );
          return TSPPromise.resolve(new TSPDate(timestamp, this._offset));
        } catch (error) {
          if (%is_trap%(error)) throw error;
          return TSPPromise.reject(
            error instanceof g.Error ? error : new g.Error("" + error)
          );
        }
      }
      withYear(year) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          year, parts.month, parts.day,
          parts.hour, parts.minute, parts.second, parts.millisecond
        );
      }
      withMonth(month) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, month, parts.day,
          parts.hour, parts.minute, parts.second, parts.millisecond
        );
      }
      withDay(day) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, parts.month, day,
          parts.hour, parts.minute, parts.second, parts.millisecond
        );
      }
      withHour(hour) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, parts.month, parts.day,
          hour, parts.minute, parts.second, parts.millisecond
        );
      }
      withMinute(minute) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, parts.month, parts.day,
          parts.hour, minute, parts.second, parts.millisecond
        );
      }
      withSecond(second) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, parts.month, parts.day,
          parts.hour, parts.minute, second, parts.millisecond
        );
      }
      withMillisecond(millisecond) {
        const parts = partsFromTimestamp(this._timestamp, this._offset);
        return this._derive(
          parts.year, parts.month, parts.day,
          parts.hour, parts.minute, parts.second, millisecond
        );
      }
      equals(other) {
        return other instanceof TSPDate && this._timestamp === other._timestamp;
      }
      compareTo(other) {
        if (this._timestamp < other._timestamp) return 0;
        if (this._timestamp > other._timestamp) return 2;
        return 1;
      }
      hashCode() {
        return %int%.normalize(this._timestamp);
      }
      toString() {
        return this.toIsoString();
      }
    }
    define_ifaces(TSPDate.prototype, ["Equatable", "Comparable", "Hashable"]);
    return { Month: MONTH, Weekday: WEEKDAY, Date: TSPDate };
  })();
  const TSPEncodingModule = (() => {
    const JsonValue = g.Object.freeze({
      Null: %variant%("JsonValue", "Null", []),
      Boolean: %variant%("JsonValue", "Boolean", ["value"]),
      Number: %variant%("JsonValue", "Number", ["value"]),
      String: %variant%("JsonValue", "String", ["value"]),
      Array: %variant%("JsonValue", "Array", ["items"]),
      Object: %variant%("JsonValue", "Object", ["entries"]),
    });
    const convertJson = (value) => {
      if (value === null) return JsonValue.Null();
      if (typeof value === "boolean") return JsonValue.Boolean(value);
      if (typeof value === "number") return JsonValue.Number(value);
      if (typeof value === "string") return JsonValue.String(value);
      if (g.Array.isArray(value)) {
        const items = [];
        for (let index = 0; index < value.length; index += 1) {
          items[items.length] = convertJson(value[index]);
        }
        return JsonValue.Array(items);
      }
      if (typeof value === "object") {
        const entries = new TSPMap();
        const keys = g.Object.keys(value);
        for (let index = 0; index < keys.length; index += 1) {
          const key = keys[index];
          entries.set(key, convertJson(value[key]));
        }
        return JsonValue.Object(entries);
      }
      throw new g.Error("JSON value cannot be represented");
    };
    const parseJson = (text) => {
      try {
        if (typeof text !== "string") throw new g.Error("Json.parse requires a String");
        let parsed;
        try {
          parsed = g.JSON.parse(text);
        } catch (error) {
          throw new g.Error("invalid JSON");
        }
        return TSPPromise.resolve(convertJson(parsed));
      } catch (error) {
        if (%is_trap%(error)) throw error;
        return TSPPromise.reject(
          error instanceof g.Error ? error : new g.Error("" + error)
        );
      }
    };
    const stringifyJson = (value, indent) => {
      try {
        let width = 0;
        if (indent !== void 0) {
          if (typeof indent !== "bigint") {
            throw new g.Error("Json.stringify indent must be an Int");
          }
          if (indent > 0n) width = g.Number(indent);
        }
        const indentText = (depth) => {
          let text = "";
          const count = width * depth;
          for (let index = 0; index < count; index += 1) text += " ";
          return text;
        };
        const stack = [];
        const contains = (container) => {
          for (let index = 0; index < stack.length; index += 1) {
            if (stack[index] === container) return true;
          }
          return false;
        };
        const serialize = (current, depth) => {
          if (current === null || typeof current !== "object") {
            throw new g.Error("expected a JsonValue");
          }
          const tag = current.__tsp_tag;
          if (tag === JsonValue.Null) return "null";
          if (tag === JsonValue.Boolean) {
            if (typeof current.value !== "boolean") {
              throw new g.Error("invalid JsonValue.Boolean payload");
            }
            return current.value ? "true" : "false";
          }
          if (tag === JsonValue.Number) {
            if (typeof current.value !== "number" || !g.Number.isFinite(current.value)) {
              throw new g.Error("JSON cannot serialize non-finite numbers");
            }
            return g.JSON.stringify(current.value);
          }
          if (tag === JsonValue.String) {
            if (typeof current.value !== "string") {
              throw new g.Error("invalid JsonValue.String payload");
            }
            return g.JSON.stringify(current.value);
          }
          if (tag === JsonValue.Array) {
            const items = current.items;
            if (!g.Array.isArray(items)) {
              throw new g.Error("invalid JsonValue.Array payload");
            }
            if (contains(items)) throw new g.Error("cyclic JsonValue cannot be serialized");
            if (items.length === 0) return "[]";
            stack[stack.length] = items;
            const parts = [];
            for (let index = 0; index < items.length; index += 1) {
              parts[parts.length] = serialize(items[index], depth + 1);
            }
            stack.length -= 1;
            if (width === 0) return "[" + parts.join(",") + "]";
            const childIndent = indentText(depth + 1);
            const closeIndent = indentText(depth);
            return "[\n" + childIndent + parts.join(",\n" + childIndent) +
              "\n" + closeIndent + "]";
          }
          if (tag === JsonValue.Object) {
            const entries = current.entries;
            if (!(entries instanceof TSPMap)) {
              throw new g.Error("invalid JsonValue.Object payload");
            }
            if (contains(entries)) throw new g.Error("cyclic JsonValue cannot be serialized");
            stack[stack.length] = entries;
            const parts = [];
            for (const pair of %iter%(entries)) {
              const key = pair[0];
              if (typeof key !== "string") {
                throw new g.Error("JSON object keys must be Strings");
              }
              const separator = width === 0 ? ":" : ": ";
              parts[parts.length] =
                g.JSON.stringify(key) + separator + serialize(pair[1], depth + 1);
            }
            stack.length -= 1;
            if (parts.length === 0) return "{}";
            if (width === 0) return "{" + parts.join(",") + "}";
            const childIndent = indentText(depth + 1);
            const closeIndent = indentText(depth);
            return "{\n" + childIndent + parts.join(",\n" + childIndent) +
              "\n" + closeIndent + "}";
          }
          throw new g.Error("expected a JsonValue");
        };
        return TSPPromise.resolve(serialize(value, 0));
      } catch (error) {
        if (%is_trap%(error)) throw error;
        return TSPPromise.reject(
          error instanceof g.Error ? error : new g.Error("" + error)
        );
      }
    };
    const Json = g.Object.freeze({ parse: parseJson, stringify: stringifyJson });
    const Base64Alphabet = g.Object.freeze({ Standard: 0n, UrlSafe: 1n });
    const STANDARD_TABLE = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL_SAFE_TABLE = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const selectBase64Table = (alphabet) => {
      if (alphabet === void 0 || alphabet === 0n || alphabet === 0) return STANDARD_TABLE;
      if (alphabet === 1n || alphabet === 1) return URL_SAFE_TABLE;
      %trap%("unknown Base64 alphabet");
    };
    const encodeBase64 = (bytes, alphabet) => {
      const table = selectBase64Table(alphabet);
      const output = [];
      let accumulator = 0;
      let bits = 0;
      for (const raw of %iter%(bytes)) {
        let byte;
        if (typeof raw === "bigint") {
          if (raw < 0n || raw > 255n) %trap%("Base64 byte is outside UInt8 range");
          byte = g.Number(raw);
        } else if (typeof raw === "number" && g.Number.isInteger(raw) && raw >= 0 && raw <= 255) {
          byte = raw;
        } else {
          %trap%("Base64.encode requires UInt8 bytes");
        }
        accumulator = (accumulator << 8) | byte;
        bits += 8;
        while (bits >= 6) {
          bits -= 6;
          output[output.length] = table[(accumulator >> bits) & 63];
          accumulator &= (1 << bits) - 1;
        }
      }
      if (bits > 0) {
        output[output.length] = table[(accumulator << (6 - bits)) & 63];
      }
      while (output.length % 4 !== 0) output[output.length] = "=";
      return output.join("");
    };
    const decodeBase64 = (text, alphabet) => {
      try {
        if (typeof text !== "string") throw new g.Error("Base64.decode requires a String");
        const table = selectBase64Table(alphabet);
        if (text.length === 0) return TSPPromise.resolve([]);
        if (text.length % 4 !== 0) {
          throw new g.Error("invalid Base64 length");
        }
        let padding = 0;
        let end = text.length;
        while (end > 0 && text[end - 1] === "=") {
          padding += 1;
          end -= 1;
        }
        if (padding > 2) throw new g.Error("invalid Base64 padding");
        for (let index = 0; index < end; index += 1) {
          if (text[index] === "=") throw new g.Error("invalid Base64 padding");
        }
        if (padding === 0) {
          if (end % 4 !== 0) throw new g.Error("invalid Base64 padding");
        } else if (end % 4 !== 4 - padding) {
          throw new g.Error("invalid Base64 padding");
        }
        const values = [];
        for (let index = 0; index < end; index += 1) {
          const character = text[index];
          let value = -1;
          for (let candidate = 0; candidate < 64; candidate += 1) {
            if (table[candidate] === character) {
              value = candidate;
              break;
            }
          }
          if (value < 0) throw new g.Error("invalid Base64 character");
          values[values.length] = value;
        }
        if (padding === 2 && (values[values.length - 1] & 15) !== 0) {
          throw new g.Error("invalid Base64 padding bits");
        }
        if (padding === 1 && (values[values.length - 1] & 3) !== 0) {
          throw new g.Error("invalid Base64 padding bits");
        }
        const bytes = [];
        for (let index = 0; index < values.length; index += 4) {
          const first = values[index];
          const second = values[index + 1];
          const third = values[index + 2];
          const fourth = values[index + 3];
          bytes[bytes.length] = g.BigInt((first << 2) | (second >> 4));
          if (index + 2 < values.length) {
            bytes[bytes.length] = g.BigInt(((second & 15) << 4) | (third >> 2));
          }
          if (index + 3 < values.length) {
            bytes[bytes.length] = g.BigInt(((third & 3) << 6) | fourth);
          }
        }
        return TSPPromise.resolve(bytes);
      } catch (error) {
        if (%is_trap%(error)) throw error;
        return TSPPromise.reject(
          error instanceof g.Error ? error : new g.Error("" + error)
        );
      }
    };
    const Base64 = g.Object.freeze({ Alphabet: Base64Alphabet, encode: encodeBase64, decode: decodeBase64 });
    const TextEncoding = g.Object.freeze({
      Utf8: 0n,
      encode(text, encoding) {
        if (encoding !== void 0 && encoding !== 0n && encoding !== 0) {
          %trap%("unknown text encoding");
        }
        if (typeof text !== "string") %trap%("TextEncoding.encode requires a String");
        const encoded = new g.TextEncoder().encode(text);
        const bytes = [];
        for (let index = 0; index < encoded.length; index += 1) {
          bytes[bytes.length] = g.BigInt(encoded[index]);
        }
        return bytes;
      },
      decode(bytes, encoding) {
        try {
          if (encoding !== void 0 && encoding !== 0n && encoding !== 0) {
            throw new g.Error("unknown text encoding");
          }
          const values = [];
          for (const raw of %iter%(bytes)) {
            if (typeof raw !== "bigint") {
              throw new g.Error("TextEncoding.decode requires UInt8 bytes");
            }
            if (raw < 0n || raw > 255n) {
              throw new g.Error("byte is outside UInt8 range");
            }
            values[values.length] = g.Number(raw);
          }
          const typed = new g.Uint8Array(values.length);
          for (let index = 0; index < values.length; index += 1) {
            typed[index] = values[index];
          }
          const decoder = new g.TextDecoder("utf-8", { fatal: true });
          let decoded;
          try {
            decoded = decoder.decode(typed);
          } catch {
            throw new g.Error("invalid UTF-8");
          }
          return TSPPromise.resolve(decoded);
        } catch (error) {
          if (%is_trap%(error)) throw error;
          return TSPPromise.reject(
            error instanceof g.Error ? error : new g.Error("invalid UTF-8")
          );
        }
      },
    });
    return {
      JsonValue,
      Json,
      Base64,
      TextEncoding,
    };
  })();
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
    Map: TSPMap,
    Set: TSPSet,
    WeakMap: g.WeakMap,
    WeakSet: g.WeakSet,
    Promise: TSPPromise,
    SettleMode,
    Iterator,
    IteratorResult: %iterator_result%,
    Ordering: %ordering%,
    Math: TSPMathModule,
    Time: TSPTimeModule,
    Encoding: TSPEncodingModule,
    ...TSPMathModule,
    ...TSPTimeModule,
    ...TSPEncodingModule,
    AbortController: TSPAbortController,
    AbortSignal: TSPAbortSignal,
    Timer: TSPTimer,
  };
})();"#
                }
                AWAIT => {
                    r#"const %await% = (() => {
  const std = %std%;
  const TSPPromise = std.Promise;
  const BasePromise = %global%.Promise;
  const baseThen = BasePromise.prototype.then;
  const box_marker = %global%.Symbol.for("tsp.box");
  const unbox = (value) => (
    value !== null && typeof value === "object" && value[box_marker] === true
      ? value.value
      : value
  );
  const box_await = (value) => ({ [box_marker]: true, value });
  return (value) => {
    if (value instanceof TSPPromise) {
      return new BasePromise((resolve, reject) => {
        baseThen.call(value, (item) => resolve(box_await(unbox(item))), reject);
      });
    }
    if (value instanceof BasePromise) {
      return new BasePromise((resolve, reject) => {
        baseThen.call(value, (item) => resolve(box_await(unbox(item))), reject);
      });
    }
    return new BasePromise((resolve) => {
      baseThen.call(BasePromise.resolve(), () => resolve(box_await(value)));
    });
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
