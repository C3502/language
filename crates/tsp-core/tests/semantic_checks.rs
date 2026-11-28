use tsp::{check, resolve_source, CheckPhase};

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected resolution to pass:\n{source}\ndiagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn assert_resolve_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[test]
fn checks_explicit_return_paths() {
    resolve_ok(
        r#"
import { Promise } from "std/async"

function choose(flag: Boolean): Number {
  if (flag) {
    return 1
  } else {
    return 2
  }
}

async function noValue(): Promise<void> {
  await Promise.resolve(1)
}

const implicit = (): Number => {
  1
}

function guarded(value: Number): Number {
  match (value) {
    _ => { return 0 }
  }
}
"#,
    );

    assert_resolve_code(
        "function missing(): Number {\n  const value = 1\n}",
        "missing-return",
    );
    assert_resolve_code(
        "import { Promise } from \"std/async\"\nasync function missing(): Promise<Number> {\n  await Promise.resolve(1)\n}",
        "missing-return",
    );
    assert_resolve_code("const missing = (): Number => {\n  1;\n}", "missing-return");
    assert_resolve_code(
        "function missing(): Number {\n  return\n}",
        "missing-return-value",
    );
    assert_resolve_code(
        r#"
function partial(flag: Boolean): Number {
  try {
    return 1
  } catch (error: Error) {
    if (flag) {
      return 2
    }
  }
}
"#,
        "missing-return",
    );
}

#[test]
fn validates_override_targets_and_static_placement() {
    resolve_ok(
        r#"
class Base {
  value: Number = 1
  static count: Number = 0
  run(): Number { return this.value }
  get current(): Number { return this.value }
  set current(value: Number) { this.value = value }
}

class Middle extends Base {
  override run(): Number { return super.run() }
}

class Derived extends Middle {
  override value: Number = 2
  override static count: Number = 1
  override get current(): Number { return this.value }
  override set current(value: Number) { this.value = value }
}
"#,
    );

    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override missing(): void {}
}
"#,
        "override-member-not-found",
    );
    assert_resolve_code(
        r#"
class Base {
  value: Number = 1
}

class Derived extends Base {
  override static value: Number = 2
}
"#,
        "override-static-mismatch",
    );

    resolve_ok(
        r#"
import { External } from "./external"

class Derived extends External {
  override value: Number = 2
}
"#,
    );
}

#[test]
fn resolves_local_type_aliases_in_source_order() {
    resolve_ok(
        r#"
interface Select {
  type First = Second
  type Second = Number
  return First
}
"#,
    );
}

#[test]
fn checks_readonly_fields_from_every_interface_parent() {
    assert_resolve_code(
        r#"
interface First {
  readonly first: Number
}

interface Second {
  readonly second: Number
}

interface Combined extends First, Second {}

function mutate(value: Combined): void {
  value.second = 2
}
"#,
        "readonly-assignment",
    );
}
