use super::common::*;

// ----------------------------------------------------------------------
// Async, match, and contextual inference
// ----------------------------------------------------------------------

#[test]
fn await_unwraps_promise_and_async_returns_check() {
    let output = check_clean(
        r#"
import type { Promise } from "std/async";
import type { Error } from "std";
async function produce(): Promise<Int, Error> { return 1; }
async function load(): Promise<Int, Error> {
  const value = await produce();
  return value;
}
"#,
    );
    let load = entry_symbol(&output, "load");
    assert!(output.checked.binding_types.contains_key(&load));
}

#[test]
fn conditional_and_match_expressions_derive_common_types() {
    let output = check_clean(
        r#"
let flag: Boolean = true;
const chosen = flag ? 1 : 2;
const matched = match (2) {
  1 => "one",
  _ => "other"
};
"#,
    );
    let int = output.world.well_known().int;
    let string = output.world.well_known().string;
    assert_nominal_type(&output, "chosen", int);
    assert_nominal_type(&output, "matched", string);
}

#[test]
fn array_and_tuple_context_inference() {
    let output = check_clean(
        r#"
let numbers = [1, 2, 3];
const tuple: [Int, String] = [1, "a"];
const roTuple: readonly [Int, String] = tuple;
"#,
    );
    let array = output
        .world
        .well_known()
        .array
        .expect("std/collections Array");
    let ty = binding_type(&output, "numbers");
    match output.world.arena.get(ty) {
        Type::Nominal { symbol, args } => {
            assert_eq!(*symbol, array);
            assert_eq!(
                nominal_symbol(&output, args[0]),
                output.world.well_known().int
            );
        }
        other => panic!("unexpected array type {other:?}"),
    }
    let tuple_ty = binding_type(&output, "tuple");
    assert!(
        matches!(output.world.arena.get(tuple_ty), Type::Tuple { is_readonly: false, elements } if elements.len() == 2)
    );
    let ro_ty = binding_type(&output, "roTuple");
    assert!(matches!(
        output.world.arena.get(ro_ty),
        Type::Tuple {
            is_readonly: true,
            ..
        }
    ));
}

#[test]
fn constructor_parameter_properties_are_checked_as_fields() {
    check_clean(
        r#"
interface Point {
  x: Int;
  readonly y: Int;
}
class Vec2 implements Point {
  constructor(public x: Int, public readonly y: Int) {}
  sum(): Int {
    return this.x + this.y;
  }
  bumpX(): void {
    this.x = this.x + 1;
  }
}
let point: Point = Vec2(1, 2);
let total = point.x + point.y;
"#,
    );

    check_with_error(
        r#"
class Vec2 {
  constructor(public x: Int, public readonly y: Int) {}
  bumpY(): void {
    this.y = 1;
  }
}
"#,
        "E3046",
    );

    check_with_error(
        r#"
class Vec2 {
  constructor(public x: Int, public readonly y: Int) {}
}
let point = Vec2(1, 2);
point.y = 3;
"#,
        "E3046",
    );

    check_with_error(
        r#"
class Vault {
  constructor(private secret: Int, protected guarded: Int) {}
}
let vault = Vault(1, 2);
let leaked = vault.secret;
"#,
        "E3044",
    );

    check_with_error(
        r#"
class Vault {
  constructor(private secret: Int, protected guarded: Int) {}
}
let vault = Vault(1, 2);
let leaked = vault.guarded;
"#,
        "E3044",
    );

    check_with_error(
        r#"
class Vault {
  constructor(private secret: Int, protected guarded: Int) {}
}
class Child extends Vault {
  read(): Int {
    return this.secret;
  }
}
"#,
        "E3044",
    );

    check_clean(
        r#"
class Vault {
  constructor(private secret: Int, protected guarded: Int) {}
  read(): Int {
    return this.secret + this.guarded;
  }
}
class Child extends Vault {
  childRead(): Int {
    return this.guarded;
  }
}
let vault = Vault(1, 2);
let value = vault.read();
"#,
    );

    check_with_error(
        r#"
interface Named {
  label: String;
}
class Hidden implements Named {
  constructor(private label: String) {}
}
"#,
        "E3010",
    );
}
