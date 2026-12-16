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
pub(crate) const BINOP: &str = "binop";
pub(crate) const UNOP: &str = "unop";
pub(crate) const INDEX_GET: &str = "index_get";
pub(crate) const INDEX_SET: &str = "index_set";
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
    (BINOP, "__tsp_binop"),
    (UNOP, "__tsp_unop"),
    (INDEX_GET, "__tsp_index_get"),
    (INDEX_SET, "__tsp_index_set"),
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
        WITH_TARGS | GET_TARGS => &[TARGS_STACK],
        DESC => &[GLOBAL, IFACES, IFACE_HAS, TARGS_SYM, GET_TARGS],
        BINOP => &[TRAP, IFACE_HAS],
        UNOP => &[TRAP, IFACE_HAS],
        INDEX_GET => &[TRAP, IFACE_HAS, GLOBAL],
        INDEX_SET => &[TRAP, IFACE_HAS],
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
        case "Number": return typeof value === "number";
        case "String": return typeof value === "string";
        case "Boolean": return typeof value === "boolean";
        case "BigInt": return typeof value === "bigint";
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
  switch (op) {
    case "+": {
      const f = invoke("Addition", "add");
      if (f) return f(right);
      const concat = invoke("Concatenable", "concat");
      if (concat) return concat(right);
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
      if (typeof left === "bigint" && right === 0n) %trap%("division by zero");
      return left / right;
    }
    case "%": {
      const f = invoke("Remainder", "remainder");
      if (f) return f(right);
      if (typeof left === "bigint" && right === 0n) %trap%("remainder by zero");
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
    if (typeof key !== "number" || key < 0 || key % 1 !== 0 || key >= object.length) {
      %trap%("index out of bounds: " + key);
    }
    return object[key];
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
  return object[key];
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
  if (typeof object.set === "function" && !%global%.Array.isArray(object)) {
    object.set(key, value);
    return value;
  }
  object[key] = value;
  return value;
}"#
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
  patch(g.String.prototype, "codeUnits", function () {
    let index = 0;
    const text = this;
    return make_iter({
      next() {
        if (index >= text.length) return { done: true, value: void 0 };
        return { done: false, value: text.charCodeAt(index++) };
      },
      return() {},
    });
  });
  patch(g.String.prototype, "codePoints", function () {
    let index = 0;
    const text = this;
    return make_iter({
      next() {
        if (index >= text.length) return { done: true, value: void 0 };
        const point = text.codePointAt(index);
        const chunk = g.String.fromCodePoint(point);
        index += chunk.length;
        return { done: false, value: chunk };
      },
      return() {},
    });
  });
  patch(g.String.prototype, "graphemes", function () {
    const items = [];
    if (typeof g.Intl !== "undefined" && typeof g.Intl.Segmenter === "function") {
      const segmenter = new g.Intl.Segmenter(void 0, { granularity: "grapheme" });
      for (const part of segmenter.segment(this)) items.push(part.segment);
    } else {
      for (const character of this) items.push(character);
    }
    return make_iter(items[g.Symbol.iterator]());
  });
  patch(g.String.prototype, "iterator", function () {
    return this.codePoints();
  });
  patch(g.Array.prototype, "get", function (index) {
    if (typeof index !== "number" || index < 0 || index % 1 !== 0 || index >= this.length) {
      %trap%("index out of bounds: " + index);
    }
    return this[index];
  });
  patch(g.Array.prototype, "set", function (index, value) {
    if (typeof index !== "number" || index < 0 || index % 1 !== 0 || index >= this.length) {
      %trap%("index out of bounds: " + index);
    }
    this[index] = value;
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
    for (const value of %iter%(items)) total += value;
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
  const TSPJSON = {
    parse(text) { return g.JSON.parse(text); },
    stringify(value, replacer, space) { return g.JSON.stringify(value, replacer, space); },
    rawJSON(text) { return g.JSON.rawJSON ? g.JSON.rawJSON(text) : text; },
    isRawJSON(value) { return g.JSON.isRawJSON ? g.JSON.isRawJSON(value) : false; },
  };
  class TSPWeakRef {
    constructor(target) {
      if (target !== null && (typeof target === "object" || typeof target === "function")) {
        this.ref = new g.WeakRef(target);
      } else {
        this.value = target;
      }
    }
    deref() { return this.ref ? this.ref.deref() : this.value; }
  }
  return {
    Object: g.Object,
    Number: g.Number,
    String: g.String,
    Boolean: g.Boolean,
    BigInt: g.BigInt,
    Symbol: g.Symbol,
    Error: g.Error,
    RegExp: g.RegExp,
    WeakRef: TSPWeakRef,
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
    ArrayBuffer: g.ArrayBuffer,
    SharedArrayBuffer: g.SharedArrayBuffer,
    DataView: g.DataView,
    Int8Array: g.Int8Array,
    Uint8Array: g.Uint8Array,
    Uint8ClampedArray: g.Uint8ClampedArray,
    Int16Array: g.Int16Array,
    Uint16Array: g.Uint16Array,
    Int32Array: g.Int32Array,
    Uint32Array: g.Uint32Array,
    Float16Array: g.Float16Array || g.Float32Array,
    Float32Array: g.Float32Array,
    Float64Array: g.Float64Array,
    BigInt64Array: g.BigInt64Array,
    BigUint64Array: g.BigUint64Array,
    Atomics: g.Atomics,
    TextEncoder: g.TextEncoder,
    TextDecoder: g.TextDecoder,
    AbortController: g.AbortController,
    AbortSignal: g.AbortSignal,
    setTimeout: g.setTimeout,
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
