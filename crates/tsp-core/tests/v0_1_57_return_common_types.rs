use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected resolve diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn infers_common_return_types_for_functions_arrows_and_methods() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

class Base {}
class Derived extends Base {}

class Service {
  value() {
    return 1
  }

  choose(flag: Boolean) {
    if (flag) {
      return 1
    }
    return 2
  }
}

function literal(flag: Boolean) {
  return flag ? 1 : 2
}

function branched(flag: Boolean) {
  if (flag) {
    return "left"
  }
  return "right"
}

function inherited(flag: Boolean) {
  return flag ? new Derived() : new Base()
}

function matchedPaths(flag: Boolean) {
  match (flag) {
    true => {
      return 1
    }
    false => {
      return 2
    }
  }
}

const block = (flag: Boolean) => {
  if (flag) {
    return "left"
  }
  return "right"
}

const expression = (flag: Boolean) => (flag ? 1 : 2)

const implicitTail = (flag: Boolean) => {
  flag ? 1 : 2
}

const matchedTail = (flag: Boolean) => {
  match (flag) {
    true => 1,
    false => 2,
  }
}

async function load() {
  return 1
}

const asyncBlock = async (flag: Boolean) => {
  if (flag) {
    return "left"
  }
  return "right"
}

const service = new Service()
const count: Number = service.value()
const chosen: Number = service.choose(true)
const base: Base = inherited(true)
const matched: Number = matchedPaths(true)
const text: String = block(true)
const number: Number = expression(true)
const tailNumber: Number = implicitTail(true)
const matchNumber: Number = matchedTail(true)
const pending: Promise<Number, never> = load()
const pendingText: Promise<String, never> = asyncBlock(true)
"#,
    );
}

#[test]
fn rejects_ambiguous_or_incomplete_inferred_return_types() {
    assert_code(
        r#"
function mixed(flag: Boolean) {
  if (flag) {
    return 1
  }
  return "text"
}
"#,
        "return-type-inference",
    );
    assert_code(
        r#"
function incomplete(flag: Boolean) {
  if (flag) {
    return 1
  }
}
"#,
        "return-type-inference",
    );
    assert_code(
        r#"
function conditional(flag: Boolean) {
  return flag ? 1 : "text"
}
"#,
        "conditional-type",
    );
    assert_code(
        r#"
const block = (flag: Boolean) => {
  if (flag) {
    return 1
  }
  return "text"
}
"#,
        "return-type-inference",
    );
    assert_code(
        r#"
class Service {
  value(flag: Boolean) {
    if (flag) {
      return 1
    }
    return "text"
  }
}
"#,
        "return-type-inference",
    );
    assert_code(
        r#"
function unknownPath(flag: Boolean, value: unknown) {
  if (flag) {
    return 1
  }
  return value
}
"#,
        "return-type-inference",
    );
    assert_code(
        r#"
function unknownConditional(flag: Boolean, value: unknown) {
  return flag ? 1 : value
}
"#,
        "conditional-type",
    );
}

#[test]
fn uses_inferred_async_and_method_return_types_in_assignability_checks() {
    assert_code(
        r#"
import { Promise } from "std/async"

async function load() {
  return 1
}

const wrong: Promise<String, never> = load()
"#,
        "initializer-type-mismatch",
    );
    assert_code(
        r#"
class Service {
  value() {
    return 1
  }
}

const wrong: String = new Service().value()
"#,
        "initializer-type-mismatch",
    );
}
