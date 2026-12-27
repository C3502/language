//! Integration tests for Phase 2 Milestone 2B-2: bidirectional type checking.
//!
//! Each test builds an entry module with [`check_file`] (or checks a standard
//! library declaration file with [`check_disk_file`]), asserts the expected
//! diagnostics, and inspects inferred binding types and resolved calls.

use std::path::Path;

use tsp_diagnostics::render_all;
use tsp_sema::ty::{LiteralTypeValue, Type, TypeId};
use tsp_sema::{check_disk_file, check_file, ResolvedCall, SymbolId, TypeCheckOutput};

fn render_output(output: &TypeCheckOutput) -> String {
    let diagnostics = output.all_diagnostics();
    render_all(&diagnostics, &output.analysis.sources)
}

fn check_clean(source: &str) -> TypeCheckOutput {
    let output = check_file("/entry.tsp", source);
    assert!(
        !output.has_errors(),
        "expected a clean type check, got:\n{}",
        render_output(&output)
    );
    output
}

fn check_with_error(source: &str, code: &str) -> TypeCheckOutput {
    let output = check_file("/entry.tsp", source);
    assert!(
        output.has_errors(),
        "expected diagnostic `{code}`, but the check was clean"
    );
    assert!(
        output
            .all_diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
        "expected diagnostic `{code}`, got:\n{}",
        render_output(&output)
    );
    output
}

fn entry_symbol(output: &TypeCheckOutput, name: &str) -> SymbolId {
    output
        .analysis
        .symbols
        .iter_symbols()
        .find(|symbol| symbol.module == output.analysis.modules.entry && symbol.name == name)
        .unwrap_or_else(|| panic!("no entry symbol named `{name}`"))
        .id
}

fn binding_type(output: &TypeCheckOutput, name: &str) -> TypeId {
    let symbol = entry_symbol(output, name);
    *output
        .checked
        .binding_types
        .get(&symbol)
        .unwrap_or_else(|| panic!("binding `{name}` has no recorded type"))
}

fn nominal_symbol(output: &TypeCheckOutput, ty: TypeId) -> Option<SymbolId> {
    match output.world.arena.get(ty) {
        Type::Nominal { symbol, .. } => Some(*symbol),
        _ => None,
    }
}

fn assert_nominal_type(output: &TypeCheckOutput, binding: &str, expected: Option<SymbolId>) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    assert_eq!(
        nominal_symbol(output, ty),
        expected,
        "binding `{binding}` has type `{display}`, expected `{expected:?}`"
    );
}

fn assert_literal_int(output: &TypeCheckOutput, binding: &str, expected: i64) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::Int(value)) => assert_eq!(*value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected}"
        ),
    }
}

fn assert_literal_string(output: &TypeCheckOutput, binding: &str, expected: &str) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::String(value)) => assert_eq!(value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected:?}"
        ),
    }
}

fn assert_literal_bool(output: &TypeCheckOutput, binding: &str, expected: bool) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::Bool(value)) => assert_eq!(*value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected:?}"
        ),
    }
}

fn std_module_symbol(output: &TypeCheckOutput, specifier: &str, name: &str) -> SymbolId {
    let module = output
        .analysis
        .modules
        .iter()
        .find(|module| module.specifier == specifier)
        .unwrap_or_else(|| panic!("module `{specifier}` is not loaded"))
        .id;
    let target = output
        .analysis
        .symbols
        .module_exports(module)
        .and_then(|exports| exports.named.get(name))
        .unwrap_or_else(|| panic!("`{specifier}` does not export `{name}`"));
    target
        .ty
        .or(target.value)
        .unwrap_or_else(|| panic!("export `{name}` has no symbol"))
}

fn resolved_call_contains(output: &TypeCheckOutput, expected: &ResolvedCall) -> bool {
    output
        .checked
        .resolved_calls
        .values()
        .any(|call| call == expected)
}

fn resolved_call_count(output: &TypeCheckOutput, expected: &ResolvedCall) -> usize {
    output
        .checked
        .resolved_calls
        .values()
        .filter(|call| *call == expected)
        .count()
}

// ----------------------------------------------------------------------
// Numeric, boolean, and string operators
// ----------------------------------------------------------------------

#[test]
fn int_and_float_never_mix_implicitly() {
    check_with_error(
        r#"
let a: Int = 1;
let b: Float = 1.5;
let mixed = a + b;
"#,
        "E3031",
    );
    check_with_error(
        r#"
let a: Int = 1;
let b: Float = 1.5;
let mixed = a == b;
"#,
        "E3031",
    );
}

#[test]
fn integer_literals_adapt_to_float_and_fixed_width_contexts() {
    let output = check_clean(
        r#"
const f: Float = 1;
const f32: Float.Float32 = 2;
const i8: Int.Int8 = 3;
const i32: Int.Int32 = 4;
const u64: Int.UInt64 = 5;
"#,
    );
    let well_known = output.world.well_known();
    assert_nominal_type(&output, "f", well_known.float);
    assert_nominal_type(&output, "f32", well_known.float32);
    assert_nominal_type(&output, "i8", well_known.int8);
    assert_nominal_type(&output, "i32", well_known.int32);
    assert_nominal_type(&output, "u64", well_known.uint64);
}

#[test]
fn integer_division_returns_int_and_float_bitwise_is_rejected() {
    let output = check_clean(
        r#"
let a: Int = 4;
let b: Int = 2;
const quotient = a / b;
"#,
    );
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "quotient", int);

    for (expression, code) in [
        ("f & f", "E3028"),
        ("f | f", "E3028"),
        ("f ^ f", "E3028"),
        ("~f", "E3020"),
        ("f << 1", "E3028"),
        ("f >> 1", "E3028"),
        ("f >>> 1", "E3028"),
    ] {
        let source = format!(
            r#"
let f: Float = 1.5;
const bad = {expression};
"#
        );
        check_with_error(&source, code);
    }
}

#[test]
fn logical_operators_require_boolean_operands() {
    for expression in ["1 && true", "true || 1"] {
        let source = format!(
            r#"
const bad = {expression};
"#
        );
        check_with_error(&source, "E3025");
    }
    check_with_error(
        r#"
const bad = !1;
"#,
        "E3032",
    );

    let output = check_clean(
        r#"
let flag: Boolean = true;
const conjunct = flag && true;
const disjunct = flag || false;
const negated = !flag;
"#,
    );
    let boolean = output.world.well_known().boolean;
    assert_nominal_type(&output, "conjunct", boolean);
    assert_nominal_type(&output, "disjunct", boolean);
    assert_nominal_type(&output, "negated", boolean);
}

#[test]
fn nullish_coalescing_strips_nullish_and_unions_results() {
    let output = check_clean(
        r#"
let value: Int | undefined = 1;
const fallback = value ?? "none";
const literal = null ?? 1;
"#,
    );
    assert_literal_int(&output, "literal", 1);
    let display = output
        .world
        .arena
        .display(binding_type(&output, "fallback"), &output.analysis.symbols);
    assert!(
        display.contains("Int") && display.contains("String"),
        "unexpected fallback type `{display}`"
    );
}

#[test]
fn string_addition_concatenates() {
    let output = check_clean(
        r#"
let left: String = "a";
let right: String = "b";
const joined = left + right;
const number = 1 + 2;
"#,
    );
    let string = output.world.well_known().string;
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "joined", string);
    assert_nominal_type(&output, "number", int);
}

// ----------------------------------------------------------------------
// Literals, widening, and mutability
// ----------------------------------------------------------------------

#[test]
fn const_keeps_literal_types_and_let_widens() {
    let output = check_clean(
        r#"
const exact = 1;
let widened = 1;
const exactText = "hello";
let widenedText = "hello";
const exactFlag = true;
let widenedFlag = true;
"#,
    );
    assert_literal_int(&output, "exact", 1);
    assert_literal_string(&output, "exactText", "hello");
    assert_literal_bool(&output, "exactFlag", true);
    // `let` widens primitive literals to their nominal primitive types.
    assert_nominal_type(&output, "widened", output.world.well_known().int);
    assert_nominal_type(&output, "widenedText", output.world.well_known().string);
    assert_nominal_type(&output, "widenedFlag", output.world.well_known().boolean);
}

#[test]
fn const_and_readonly_targets_reject_assignment() {
    check_with_error(
        r#"
const x = 1;
x = 2;
"#,
        "E3046",
    );

    check_with_error(
        r#"
class Config {
  readonly limit: Int = 1;
}
let config = Config();
config.limit = 2;
"#,
        "E3046",
    );

    check_with_error(
        r#"
import type { ReadonlyArray } from "std/collections";
let values: ReadonlyArray<Int> = [1, 2];
values[0] = 3;
"#,
        "E3046",
    );

    check_with_error(
        r#"
let tuple: readonly [Int, String] = [1, "a"];
tuple[0] = 2;
"#,
        "E3046",
    );
}

#[test]
fn using_bindings_reject_assignment() {
    check_with_error(
        r#"
using resource = 1;
resource = 2;
"#,
        "E3046",
    );
}

#[test]
fn mutable_fields_and_arrays_allow_assignment() {
    check_clean(
        r#"
import type { Array } from "std/collections";
class Config {
  limit: Int = 1;
}
let config = Config();
config.limit = 2;
let values: Array<Int> = [1, 2];
values[0] = 3;
let tuple: [Int, String] = [1, "a"];
tuple[0] = 2;
"#,
    );
}

// ----------------------------------------------------------------------
// Classes, interfaces, and access control
// ----------------------------------------------------------------------

#[test]
fn class_must_implement_abstract_members() {
    let output = check_with_error(
        r#"
abstract class Base {
  abstract name(): String;
}
class Missing extends Base {}
"#,
        "E3010",
    );
    assert!(output.has_errors());

    check_clean(
        r#"
abstract class Base {
  abstract name(): String;
}
class Good extends Base {
  name(): String { return "ok"; }
}
abstract class StillAbstract extends Base {}
"#,
    );
}

#[test]
fn inherited_method_overloads_remain_visible_when_partially_overridden() {
    check_clean(
        r#"
class Base {
  foo(x: Int): Int { return x; }
  foo(x: String): String { return x; }
}
class Sub extends Base {
  foo(x: Int): Int { return x + 1; }
}
const from_int: Int = Sub().foo(1);
const from_string: String = Sub().foo("ok");
const as_base: String = (Sub() as Base).foo("ok");
"#,
    );

    check_with_error(
        r#"
class Base {
  foo(x: Int): Int { return x; }
}
class Sub extends Base {
  foo(x: Int): String { return "bad"; }
}
"#,
        "E3014",
    );
}

#[test]
fn accessor_contracts_preserve_read_and_write_capabilities() {
    // Overriding only one accessor keeps the other direction inherited from
    // the concrete base class, both for checking and member lookup.
    check_clean(
        r#"
class Base {
  public _value: Int = 0
  get value(): Int { return this._value }
  set value(next: Int) { this._value = next }
}
class Child extends Base {
  set value(next: Int) { this._value = next + 1 }
}
let child = Child();
const read_value: Int = child.value;
child.value = 2;
"#,
    );
    check_clean(
        r#"
class Base {
  get value(): Int { return 1; }
  set value(next: Int) {}
}
class Child extends Base {
  get value(): Int { return 2; }
}
let child = Child();
const read_value: Int = child.value;
child.value = 2;
"#,
    );
    check_clean(
        r#"
class ReadOnlyBase {
  get x(): Int { return 1; }
}
class AddsSetter extends ReadOnlyBase {
  set x(value: Int) {}
}
let with_setter = AddsSetter();
const read_x: Int = with_setter.x;
with_setter.x = 2;
class WriteOnlyBase {
  set x(value: Int) {}
}
class AddsGetter extends WriteOnlyBase {
  get x(): Int { return 1; }
}
let with_getter = AddsGetter();
const read_y: Int = with_getter.x;
with_getter.x = 2;
"#,
    );

    // An abstract/interface direction is not implemented just because the
    // opposite concrete accessor exists.
    check_with_error(
        r#"
interface I {
  get x(): Int;
}
class Sub implements I {
  set x(value: Int) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
abstract class Base {
  abstract get x(): Int;
}
class Sub extends Base {
  set x(value: Int) {}
}
"#,
        "E3010",
    );
    check_with_error(
        r#"
interface I {
  set x(value: Int);
}
class Sub implements I {
  get x(): Int { return 1; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
abstract class Base {
  abstract set x(value: Int);
}
class Sub extends Base {
  get x(): Int { return 1; }
}
"#,
        "E3010",
    );

    // A field shadows the whole property; a readonly field cannot implement a
    // writable interface field or accessor.
    check_with_error(
        r#"
interface I {
  x: Int;
}
class Sub implements I {
  readonly x: Int = 1;
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
interface I {
  x: Int;
}
class Sub implements I {
  get x(): Int { return 1; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
  set x(value: Int) {}
}
class Sub extends Base {
  readonly x: Int = 1;
}
"#,
        "E3014",
    );

    // Existing getter/setter overrides remain type- and visibility-checked.
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  get x(): String { return "bad"; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  set x(value: Int) {}
}
class Sub extends Base {
  set x(value: String) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  private get x(): Int { return 2; }
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  get x(): Int { return 1; }
}
class Sub extends Base {
  set x(value: String) {}
}
"#,
        "E3014",
    );
    check_with_error(
        r#"
class Base {
  set x(value: Int) {}
}
class Sub extends Base {
  get x(): String { return "bad"; }
}
"#,
        "E3014",
    );

    // A write-only accessor cannot be read and a read-only one cannot be
    // assigned even after effective-property merging.
    check_with_error(
        r#"
class WriteOnly {
  set x(value: Int) {}
}
let write_only = WriteOnly();
const value: Int = write_only.x;
"#,
        "E3043",
    );
    check_with_error(
        r#"
class ReadOnly {
  get x(): Int { return 1; }
}
let read_only = ReadOnly();
read_only.x = 2;
"#,
        "E3046",
    );
}

#[test]
fn constructor_definite_assignment_is_path_sensitive() {
    check_with_error(
        r#"
class Late {
  x: Int;
  constructor() {
    return;
    this.x = 1;
  }
}
"#,
        "E3071",
    );
    check_with_error(
        r#"
class ReadBeforeWrite {
  x: Int;
  constructor() {
    let y = this.x;
    this.x = 1;
  }
}
"#,
        "E3070",
    );
    check_with_error(
        r#"
class OrdinaryParameter {
  x: Int;
  constructor(x: Int) {}
}
"#,
        "E3071",
    );
    check_clean(
        r#"
class ParameterProperty {
  constructor(public x: Int) {}
}
class Branches {
  x: Int;
  constructor(c: Boolean) {
    if (c) {
      this.x = 1;
    } else {
      this.x = 2;
    }
  }
}
"#,
    );
}

#[test]
fn interface_default_method_satisfies_implementation() {
    check_clean(
        r#"
interface Greeter {
  greeting(): String { return "hello"; }
  name(): String;
}
class Person implements Greeter {
  name(): String { return "Ada"; }
}
"#,
    );
}

#[test]
fn conflicting_interface_default_methods_are_reported() {
    check_with_error(
        r#"
interface Left {
  value(): Int { return 1; }
}
interface Right {
  value(): Int { return 2; }
}
class Both implements Left, Right {}
"#,
        "E3011",
    );

    check_clean(
        r#"
interface Left {
  value(): Int { return 1; }
}
interface Right {
  value(): Int { return 2; }
}
class Resolved implements Left, Right {
  value(): Int { return 3; }
}
"#,
    );
}

#[test]
fn class_implements_requires_object_interface() {
    check_with_error(
        r#"
class Plain {}
class Bad implements Plain {}
"#,
        "E3003",
    );
}

#[test]
fn private_and_protected_member_access_is_checked() {
    check_with_error(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
}
let vault = Vault();
let leaked = vault.secret;
"#,
        "E3044",
    );
    check_with_error(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
}
let vault = Vault();
let leaked = vault.guarded;
"#,
        "E3044",
    );
    check_clean(
        r#"
class Vault {
  private secret: Int = 1;
  protected guarded: Int = 2;
  read(): Int { return this.secret + this.guarded; }
}
class Child extends Vault {
  childRead(): Int { return this.guarded; }
}
let vault = Vault();
let ok = vault.read();
"#,
    );
}

#[test]
fn private_constructor_cannot_be_called_with_or_without_new() {
    check_with_error("const x = new Int();", "E3048");
    check_with_error("const x = Int();", "E3048");
    check_with_error(
        r#"
class Singleton {
  private constructor() {}
}
const instance = Singleton();
"#,
        "E3048",
    );
    check_with_error(
        r#"
class Singleton {
  private constructor() {}
}
const instance = new Singleton();
"#,
        "E3048",
    );
}

#[test]
fn abstract_class_cannot_be_instantiated() {
    check_with_error(
        r#"
abstract class Shape {}
const shape = Shape();
"#,
        "E3049",
    );
}

#[test]
fn cyclic_class_and_interface_inheritance_are_reported() {
    check_with_error(
        r#"
class A extends B {}
class B extends A {}
"#,
        "E3002",
    );
    check_with_error(
        r#"
interface A extends B {}
interface B extends A {}
"#,
        "E3008",
    );
}

// ----------------------------------------------------------------------
// Overload resolution and implicit calls
// ----------------------------------------------------------------------

#[test]
fn function_overloads_resolve_statically() {
    let output = check_clean(
        r#"
function pick(value: Int): Int { return value; }
function pick(value: String): String { return value; }
const chosenInt = pick(1);
const chosenString = pick("text");
"#,
    );
    let pick = entry_symbol(&output, "pick");
    assert_nominal_type(&output, "chosenInt", output.world.well_known().int);
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::Function {
                symbol: pick,
                overload_index: 0,
            }
        ),
        "missing Int overload resolution"
    );
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::Function {
                symbol: pick,
                overload_index: 1,
            }
        ),
        "missing String overload resolution"
    );
}

#[test]
fn generic_functions_infer_from_arguments() {
    let output = check_clean(
        r#"
function identity<T>(value: T): T { return value; }
const inferred = identity("hello");
const explicit = identity<Int>(1);
"#,
    );
    assert_nominal_type(&output, "inferred", output.world.well_known().string);
    assert_nominal_type(&output, "explicit", output.world.well_known().int);
}

#[test]
fn default_and_rest_parameters_are_supported() {
    let output = check_clean(
        r#"
function add(base: Int, delta: Int = 1): Int { return base + delta; }
function sum(base: Int, ...values: Int[]): Int { return base; }
const one = add(1);
const two = add(1, 2);
const rest = sum(1, 2, 3, 4);
"#,
    );
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "one", int);
    assert_nominal_type(&output, "two", int);
    assert_nominal_type(&output, "rest", int);
}

#[test]
fn fixed_length_literal_spreads_enforce_argument_arity() {
    check_with_error(
        r#"
function need(a: Int, b: Int): Int { return b; }
const tooFew = need(...[1]);
"#,
        "E3058",
    );
    check_with_error(
        r#"
function need(a: Int, b: Int): Int { return b; }
const tooMany = need(...[1, 2, 3]);
"#,
        "E3058",
    );
    check_clean(
        r#"
function need(a: Int, b: Int): Int { return b; }
function optional(a: Int, b: Int = 1): Int { return b; }
function rest(a: Int, ...values: Int[]): Int { return values.length; }
const exact = need(...[1, 2]);
const defaulted = optional(...[1]);
const extended = rest(1, ...[2, 3]);
"#,
    );
}

#[test]
fn overload_ranking_and_ambiguity() {
    // Non-generic beats generic and a fixed parameter beats a rest parameter.
    let output = check_clean(
        r#"
function ranked(x: Int): Int { return x; }
function ranked<T>(x: T): T { return x; }
function restOnly(...xs: Int[]): Int { return 0; }
function restOnly(x: Int): Int { return x; }
const rankedResult = ranked(1);
const restResult = restOnly(1);
"#,
    );
    let ranked = entry_symbol(&output, "ranked");
    let rest_only = entry_symbol(&output, "restOnly");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Function {
            symbol: ranked,
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Function {
            symbol: rest_only,
            overload_index: 1,
        }
    ));

    // Neither overload's parameter list is assignable to the other, so the
    // call is ambiguous.
    check_with_error(
        r#"
function ambiguous(a: Int, b: Int | String): Int { return a; }
function ambiguous(a: Int | String, b: Int): Int { return b; }
const value = ambiguous(1, 2);
"#,
        "E3053",
    );
}

#[test]
fn duplicate_function_overload_signatures_are_reported() {
    check_with_error(
        r#"
function duplicate(value: Int): Int { return value; }
function duplicate(value: Int): String { return "x"; }
"#,
        "E3013",
    );
}

#[test]
fn method_and_constructor_overloads_resolve() {
    let output = check_clean(
        r#"
class Calculator {
  constructor() {}
  constructor(seed: Int) {}
  add(value: Int): Int { return value; }
  add(value: String): String { return value; }
}
let calculator = Calculator();
let seeded = new Calculator(1);
const intResult = calculator.add(1);
const stringResult = calculator.add("x");
"#,
    );
    let calculator_symbol = entry_symbol(&output, "Calculator");
    assert_nominal_type(&output, "calculator", Some(calculator_symbol));
    assert_nominal_type(&output, "seeded", Some(calculator_symbol));
    assert_nominal_type(&output, "intResult", output.world.well_known().int);
    assert_nominal_type(&output, "stringResult", output.world.well_known().string);
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Method {
            owner: calculator_symbol,
            name: "add".to_string(),
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Method {
            owner: calculator_symbol,
            name: "add".to_string(),
            overload_index: 1,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Constructor {
            class_symbol: calculator_symbol,
            overload_index: 0,
        }
    ));
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::Constructor {
            class_symbol: calculator_symbol,
            overload_index: 1,
        }
    ));
}

#[test]
fn call_new_is_equivalent_to_direct_constructor_call() {
    let output = check_clean(
        r#"
class Point {
  x: Int = 0;
  constructor(x: Int) { this.x = x; }
}
const first = Point(1);
const second = new Point(2);
"#,
    );
    let point = entry_symbol(&output, "Point");
    assert_nominal_type(&output, "first", Some(point));
    assert_nominal_type(&output, "second", Some(point));
    assert_eq!(
        resolved_call_count(
            &output,
            &ResolvedCall::Constructor {
                class_symbol: point,
                overload_index: 0,
            }
        ),
        2
    );
}

#[test]
fn callable_interface_values_are_callable() {
    let output = check_clean(
        r#"
interface Mapper {
  (value: Int): String;
}
function apply(mapper: Mapper, value: Int): String {
  return mapper(value);
}
const result = apply((value) => "x", 1);
"#,
    );
    assert_nominal_type(&output, "result", output.world.well_known().string);
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::CallableValue
    ));
}

// ----------------------------------------------------------------------
// Trailing closures
// ----------------------------------------------------------------------

#[test]
fn trailing_closure_supplies_final_callback() {
    let output = check_clean(
        r#"
interface Thunk {
  (): Int;
}
function evaluate(thunk: Thunk): Int { return thunk(); }
function withArgument(value: Int, thunk: Thunk): Int { return value + thunk(); }
const constant = evaluate { 42 };
const mapped = withArgument(1) { 2 };
"#,
    );
    let int = output.world.well_known().int;
    assert_nominal_type(&output, "constant", int);
    assert_nominal_type(&output, "mapped", int);
}

#[test]
fn trailing_closure_implicit_return_and_explicit_return_agree() {
    check_clean(
        r#"
interface Thunk {
  (): String;
}
function evaluate(thunk: Thunk): String { return thunk(); }
const implicit = evaluate { "implicit" };
const explicit = evaluate { return "explicit"; };
"#,
    );
}

#[test]
fn await_inside_trailing_closure_is_rejected() {
    check_with_error(
        r#"
import type { Promise } from "std/async";
import type { Error } from "std";
async function load(): Promise<Int, Error> { return 1; }
interface Thunk {
  (): Int;
}
function evaluate(thunk: Thunk): Int { return thunk(); }
const value = evaluate { await load() };
"#,
        "E3042",
    );
}

#[test]
fn missing_argument_in_non_trailing_call_is_reported() {
    check_with_error(
        r#"
function need(value: Int): Int { return value; }
const bad = need();
"#,
        "E3058",
    );
}

// ----------------------------------------------------------------------
// Operator protocols
// ----------------------------------------------------------------------

#[test]
fn addition_protocol_dispatches_and_records_resolved_call() {
    let output = check_clean(
        r#"
import type { Addition } from "std/operator";
class Vec2 implements Addition<Vec2, Vec2> {
  x: Int = 0;
  y: Int = 0;
  add(operand: Vec2): Vec2 { return this; }
}
let a = Vec2();
let b = Vec2();
const sum = a + b;
"#,
    );
    let vec2 = entry_symbol(&output, "Vec2");
    assert_nominal_type(&output, "sum", Some(vec2));
    let addition = std_module_symbol(&output, "std/operator", "Addition");
    assert!(
        resolved_call_contains(
            &output,
            &ResolvedCall::OperatorProtocol {
                protocol: addition,
                method: "add".to_string(),
            }
        ),
        "missing Addition protocol resolution"
    );
}

#[test]
fn comparable_protocol_returns_boolean() {
    let output = check_clean(
        r#"
import type { Comparable } from "std/operator";
import { Ordering } from "std/operator";
class Score implements Comparable<Score> {
  value: Int = 0;
  compareTo(operand: Score): Ordering { return Ordering.Equal; }
}
let a = Score();
let b = Score();
const less = a < b;
"#,
    );
    assert_nominal_type(&output, "less", output.world.well_known().boolean);
    let comparable = std_module_symbol(&output, "std/operator", "Comparable");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::OperatorProtocol {
            protocol: comparable,
            method: "compareTo".to_string(),
        }
    ));
}

// ----------------------------------------------------------------------
// Casts, instanceof, tuples, and index access
// ----------------------------------------------------------------------

#[test]
fn as_rejects_statically_impossible_casts() {
    check_with_error(
        r#"
const bad = 1 as String;
"#,
        "E3041",
    );
    check_clean(
        r#"
let value: Int | String = 1;
const asInt = value as Int;
const asString = 1 as Int | String;
"#,
    );
}

#[test]
fn instanceof_returns_boolean() {
    let output = check_clean(
        r#"
class Animal {}
class Dog extends Animal {}
let dog = Dog();
const isAnimal = dog instanceof Animal;
"#,
    );
    assert_nominal_type(&output, "isAnimal", output.world.well_known().boolean);
}

#[test]
fn tuple_constant_index_checks_bounds() {
    check_with_error(
        r#"
const tuple: [Int, String] = [1, "a"];
const element = tuple[2];
"#,
        "E3045",
    );
    let output = check_clean(
        r#"
const tuple: [Int, String] = [1, "a"];
const first = tuple[0];
const second = tuple[1];
"#,
    );
    assert_nominal_type(&output, "first", output.world.well_known().int);
    assert_nominal_type(&output, "second", output.world.well_known().string);
}

#[test]
fn array_and_string_index_require_int_and_return_element_types() {
    let output = check_clean(
        r#"
import type { Array } from "std/collections";
let values: Array<String> = ["a", "b"];
let index: Int = 0;
const element = values[index];
let text: String = "abc";
const codeUnit = text[index];
"#,
    );
    assert_nominal_type(&output, "element", output.world.well_known().string);
    assert_nominal_type(&output, "codeUnit", output.world.well_known().string);

    check_with_error(
        r#"
import type { Array } from "std/collections";
let values: Array<Int> = [1, 2];
let index: String = "0";
const element = values[index];
"#,
        "E3043",
    );
}

#[test]
fn custom_index_readable_protocol_resolves_index_access() {
    let output = check_clean(
        r#"
import type { IndexReadable } from "std/operator";
class Box implements IndexReadable<Int, String> {
  get(index: Int): String { return "value"; }
}
let box = Box();
const value = box[0];
"#,
    );
    assert_nominal_type(&output, "value", output.world.well_known().string);
    let protocol = std_module_symbol(&output, "std/operator", "IndexReadable");
    assert!(resolved_call_contains(
        &output,
        &ResolvedCall::OperatorProtocol {
            protocol,
            method: "get".to_string(),
        }
    ));
}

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

// ----------------------------------------------------------------------
// Standard library declaration files
// ----------------------------------------------------------------------

#[test]
fn every_stdlib_declaration_file_checks_cleanly() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std");
    let modules = [
        "ast",
        "async",
        "collections",
        "encoding",
        "index",
        "math",
        "operator",
        "process",
        "time",
        "types",
    ];
    for name in modules {
        let path = root.join(format!("{name}.d.tsp"));
        let output = check_disk_file(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        assert!(
            !output.has_errors(),
            "standard library module `{name}` failed to type-check:\n{}",
            render_output(&output)
        );
    }
}

// ----------------------------------------------------------------------
// Tail-expression semicolon semantics (P1-1)
// ----------------------------------------------------------------------

#[test]
fn arrow_block_tail_value_requires_absence_of_semicolon() {
    check_clean(
        r#"
const good = (): Int => { 1 };
interface IntThunk {
  (): Int;
}
function evaluate(thunk: IntThunk): Int {
  return thunk();
}
const trailing = evaluate { 1 };
"#,
    );
    // An explicit return type makes the discarded tail a missing-return error.
    check_with_error(
        r#"
const bad = (): Int => { 1; };
"#,
        "E3063",
    );
    check_with_error(
        r#"
interface IntThunk {
  (): Int;
}
function evaluate(thunk: IntThunk): Int {
  return thunk();
}
const trailing = evaluate { 1; };
"#,
        "E3063",
    );
}

#[test]
fn unicode_line_terminators_and_spaces_do_not_change_tail_semantics() {
    let good = "const arrow = (): Int => {\u{2028}\u{00A0}1\u{00A0}\u{2029}};\n";
    check_clean(good);

    let bad = "const arrow = (): Int => {\u{2028}\u{00A0}1;\u{00A0}\u{2029}};\n";
    check_with_error(bad, "E3063");

    let asi = "const arrow = (): Int => {\u{00A0}1\u{2028}};\n";
    check_clean(asi);
}

// ----------------------------------------------------------------------
// `for` target and `await using` initializer typing (P0-3)
// ----------------------------------------------------------------------

#[test]
fn for_initializer_enforces_lvalue_mutability_only_for_lvalues() {
    check_clean(
        r#"
function reset(): void {}
let counter = 0;
for (counter = 1; false; ) {
}
for (counter; false; ) {
}
for (reset(); false; ) {
}
"#,
    );
    check_with_error(
        r#"
const fixed = 1;
for (fixed; false; ) {
}
"#,
        "E3046",
    );
}

#[test]
fn annotated_await_using_initializer_is_awaited_before_assignment() {
    check_clean(
        r#"
import { Promise } from "std/async";
class AsyncResource {
  async dispose(): Promise<void> {}
}
async function create(): Promise<AsyncResource> {
  return new AsyncResource();
}
async function f(): Promise<void> {
  await using direct: AsyncResource = new AsyncResource();
  await using awaited: AsyncResource = create();
}
"#,
    );
    check_with_error(
        r#"
import { Promise } from "std/async";
class AsyncResource {
  async dispose(): Promise<void> {}
}
async function f(): Promise<void> {
  await using wrong: Int = new AsyncResource();
}
"#,
        "E3055",
    );
}

#[test]
fn generic_collection_constructors_and_array_overloads_infer_cleanly() {
    check_clean(
        r#"
import { Array, Iterable, Map, Set } from "std/collections";

function checkSet(): Int {
  const set: Set<Int> = new Set<Int>([1, 2, 2]);
  return set.size
}

function checkMap(): Int {
  const map: Map<String, Int> = new Map<String, Int>([["a", 1], ["b", 2]]);
  return map.size
}

function checkIterable(items: Iterable<readonly [String, Int]>): Int {
  return 0
}

function checkIterableCall(): Int {
  return checkIterable([["a", 1], ["b", 2]])
}

function checkArrayFrom(): Int {
  const list: Array<Int> = Array.from([4, 5]);
  return list.length
}

function checkArrayFromMapper(): Int {
  const list: Array<Int> = Array.from([4, 5], (value: Int): Int => value * 2);
  return list.length
}

function checkReduce(): Int {
  return [1, 2, 3].reduce((acc: Int, value: Int): Int => acc + value, 0)
}

function checkFlatMap(): Int {
  const doubled: Array<Int> = [1, 2].flatMap((value: Int): Array<Int> => [value, value]);
  return doubled.length
}
"#,
    );
}

#[test]
fn constructor_generic_constraints_substitute_class_type_arguments() {
    check_clean(
        r#"
class Box<K> {
  constructor<U extends K>(value: U) {}
}
function make(): Int {
  const box = new Box<Int>(1);
  return 0
}
"#,
    );
    check_with_error(
        r#"
class Box<K> {
  constructor<U extends K>(value: U) {}
}
function make(): Int {
  const box = new Box<Int>("wrong");
  return 0
}
"#,
        "E3052",
    );
}

#[test]
fn flow_narrows_instanceof_in_if_and_else() {
    check_clean(
        r#"
class C {}
function f(x: C | Int): Int {
  if (x instanceof C) { let y: C = x; return 0; }
  else { let z: Int = x; return z; }
}
"#,
    );
    check_with_error(
        r#"
class C {}
function f(x: C | Int): Int {
  if (x instanceof C) { let y: C = x; return 0; }
  else { let bad: C = x; return 0; }
}
"#,
        "E3055",
    );
}

#[test]
fn flow_narrows_nullish_and_negation() {
    check_clean(
        r#"
function f(x: Int | null, u: Int | undefined): Int {
  if (x != null) { let a: Int = x; }
  if (!(x == null)) { let b: Int = x; }
  if (u != undefined) { let c: Int = u; }
  if (x == null) { return 0; }
  let d: Int = x;
  return d;
}
"#,
    );
}

#[test]
fn flow_narrows_boolean_compounds_and_ternary() {
    check_clean(
        r#"
class C { length: Int = 1; }
function f(x: C | null): Int {
  if (x != null && x instanceof C) { let a: C = x; return a.length; }
  const y: Int = x != null ? x.length : 0;
  if (x == null || x instanceof C) { return 1; }
  return y;
}
"#,
    );
}

#[test]
fn flow_invalidates_narrowing_after_assignment() {
    check_clean(
        r#"
class C {}
function f(x: C | Int): C {
  if (x instanceof C) {
    x = 1;
    let a: C | Int = x;
    return new C();
  }
  return new C();
}
"#,
    );
}

#[test]
fn flow_narrows_match_scrutinee_and_or_patterns() {
    check_clean(
        r#"
function f(x: Int | String): Int {
  match (x) {
    (n: Int) => { let y: Int = x; return y; },
    (s: String) => { let z: String = x; return 0; }
  }
  return 0;
}
function g(x: Int | String): Int {
  match (x) {
    ((n: Int) || (s: String)) => { if (x instanceof Int) { return 1; } return 0; }
  }
  return 0;
}
"#,
    );
}

#[test]
fn flow_checks_rhs_of_and_under_left_narrowing() {
    check_clean(
        r#"
function f(x: String | null): Int {
  if (x != null && x.length > 0) { return x.length; }
  return 0;
}
"#,
    );
}

#[test]
fn flow_or_else_excludes_both_alternatives() {
    check_clean(
        r#"
class C {}
function f(x: C | Int | null): Int {
  if (x == null || x instanceof C) { return 1; }
  let n: Int = x;
  return n;
}
"#,
    );
}

#[test]
fn static_typeof_preserves_value_and_callable_types() {
    let output = check_clean(
        r#"
function fn(x: Int) { return x.toString() }
function coerce(x: Int): String { return x.toString() }
function coerce(x: String): Int { return x.length }
function identity<T>(x: T): T { return x }
class Box<T> {
  constructor(public item: T) {}
  get value(): T { return this.item }
  getItem(): T { return this.item }
  get inferredValue() { return this.item }
  inferredItem() { return this.item }
  static inferredParse(x: Int) { return x.toString() }
  static parse(x: Int): String { return x.toString() }
  static parse(x: String): Int { return x.length }
}
const ten = 10
const box = new Box<Int>(ten)
type F = typeof fn
type Literal = typeof ten
type Overloads = typeof coerce
type Generic = typeof identity
type Getter = typeof box.value
type Method = typeof box.getItem
type Static = typeof Box.parse
type InferredGetter = typeof box.inferredValue
type InferredMethod = typeof box.inferredItem
type InferredStatic = typeof Box.inferredParse
type Ctor = typeof Box
const f: F = fn
const literal: Literal = 10
const overloaded: Overloads = coerce
const generic: Generic = identity
const getter: Getter = box.value
const method: Method = box.getItem
const staticMethod: Static = Box.parse
const inferredGetter: InferredGetter = box.inferredValue
const inferredMethod: InferredMethod = box.inferredItem
const inferredStatic: InferredStatic = Box.inferredParse
const ctor: Ctor = Box
function choose(f: F): String { return f(20) }
const callbackResult = choose(f)
const overloadResult = overloaded("tsp")
const genericResult = generic<Int>(1)
const methodResult = method()
const staticResult = staticMethod(1)
const inferredMethodResult = inferredMethod()
const inferredStaticResult = inferredStatic(1)
const newBox = new ctor<Int>(1)
"#,
    );
    assert_literal_int(&output, "literal", 10);
    let int = output.world.arena.well_known().int;
    let string = output.world.arena.well_known().string;
    for name in [
        "getter",
        "overloadResult",
        "genericResult",
        "methodResult",
        "inferredGetter",
        "inferredMethodResult",
    ] {
        assert_nominal_type(&output, name, int);
    }
    for name in ["callbackResult", "staticResult", "inferredStaticResult"] {
        assert_nominal_type(&output, name, string);
    }
    assert!(
        matches!(output.world.arena.get(binding_type(&output, "overloaded")), Type::OverloadSet(sigs) if sigs.len() == 2)
    );
    assert!(
        matches!(output.world.arena.get(binding_type(&output, "generic")), Type::Callable(sig) if sig.type_params.len() == 1)
    );
    assert_eq!(
        output.world.arena.get(binding_type(&output, "ctor")),
        &Type::ConstructorOf(entry_symbol(&output, "Box"))
    );
}

#[test]
fn static_typeof_rejects_symbols_without_a_readable_value() {
    let output = check_with_error("interface OnlyType {}\ntype T = typeof OnlyType", "E2103");
    assert!(
        render_output(&output).contains("`typeof` cannot be applied to `OnlyType`: not a value")
    );
    let output = check_with_error(
        r#"
class C { set value(x: Int) {} }
const c = new C()
const x: typeof c.value = 123
"#,
        "E2103",
    );
    assert!(render_output(&output).contains("`value` is not a readable member"));
}

#[test]
fn macro_context_accessor_is_rejected_outside_macro_bodies() {
    let output = check_with_error(
        r#"
import { useMacroContext } from "std/ast"
export function outside(): void {
  const context = useMacroContext()
  const alias = useMacroContext
  context
  alias
}
"#,
        "E3072",
    );
    assert_eq!(
        output
            .all_diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E3072"))
            .count(),
        2,
        "{}",
        render_output(&output)
    );

    let aliased = check_with_error(
        r#"
import { useMacroContext as access } from "std/ast"
export function outside(): void {
  access()
}
"#,
        "E3072",
    );
    assert!(render_output(&aliased).contains("only available inside a macro body"));

    let qualified = check_with_error(
        r#"
import * as ast from "std/ast"
export function outside(): void {
  ast.useMacroContext()
}
"#,
        "E3072",
    );
    assert!(render_output(&qualified).contains("only available inside a macro body"));
}

#[test]
fn macro_context_accessor_is_allowed_in_macro_bodies_and_closures() {
    check_clean(
        r#"
import { FunctionDeclaration, useMacroContext } from "std/ast"
macro inspect(fn: FunctionDeclaration): FunctionDeclaration {
  const context = useMacroContext()
  const access = () => useMacroContext()
  context
  access
  return fn
}
"#,
    );
}

#[test]
fn anonymous_default_class_members_are_semantically_checked() {
    let output = check_with_error(
        r#"
import { FunctionDeclaration, Node } from "std/ast"

macro wrongKind(fn: FunctionDeclaration): Node {
  return fn
}

export default class {
  value: Int = "wrong"
  @wrongKind
  annotated: Node
}
"#,
        "E3055",
    );
    let diagnostics = render_output(&output);
    assert!(diagnostics.contains("expected `Int`"), "{diagnostics}");
    assert!(
        diagnostics.contains("E3058") && diagnostics.contains("no matching call to `wrongKind`"),
        "{diagnostics}"
    );
}
