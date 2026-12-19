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

function choose(flag: Boolean): Int {
  if (flag) {
    return 1
  } else {
    return 2
  }
}

async function noValue(): Promise<void> {
  await Promise.resolve(1)
}

const implicit = (): Int => {
  1
}

function guarded(value: Int): Int {
  match (value) {
    _ => { return 0 }
  }
}
"#,
    );

    assert_resolve_code(
        "function missing(): Int {\n  const value = 1\n}",
        "missing-return",
    );
    assert_resolve_code(
        "import { Promise } from \"std/async\"\nasync function missing(): Promise<Int> {\n  await Promise.resolve(1)\n}",
        "missing-return",
    );
    assert_resolve_code("const missing = (): Int => {\n  1;\n}", "missing-return");
    assert_resolve_code(
        "function missing(): Int {\n  return\n}",
        "missing-return-value",
    );
    assert_resolve_code(
        r#"
function partial(flag: Boolean): Int {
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
  value: Int = 1
  static count: Int = 0
  run(): Int { return this.value }
  get current(): Int { return this.value }
  set current(value: Int) { this.value = value }
}

class Middle extends Base {
  override run(): Int { return super.run() }
}

class Derived extends Middle {
  override value: Int = 2
  override static count: Int = 1
  override get current(): Int { return this.value }
  override set current(value: Int) { this.value = value }
}
"#,
    );

    assert_resolve_code(
        r#"
class Base {
  value: Int = 1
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
  value: Int = 1
}

class Derived extends Base {
  override static value: Int = 2
}
"#,
        "override-static-mismatch",
    );

    resolve_ok(
        r#"
import { External } from "./external"

class Derived extends External {
  override value: Int = 2
}
"#,
    );
}

#[test]
fn resolves_local_type_aliases_in_source_order() {
    resolve_ok(
        r#"
type Select {
  type First = Second
  type Second = Int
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
  readonly first: Int
}

interface Second {
  readonly second: Int
}

interface Combined extends First, Second {}

function mutate(value: Combined): void {
  value.second = 2
}
"#,
        "readonly-assignment",
    );
}
