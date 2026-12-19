use tsp::{check, CheckPhase};

fn resolve_diagnostics(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.to_string())
        .collect()
}

fn resolve_codes(source: &str) -> Vec<String> {
    check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .filter_map(|diagnostic| diagnostic.diagnostic.code.clone())
        .collect()
}

fn assert_resolves(source: &str) {
    let diagnostics = resolve_diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics.join("; ")
    );
}

fn assert_code(source: &str, code: &str) {
    let codes = resolve_codes(source);
    assert!(
        codes.iter().any(|actual| actual == code),
        "expected resolve diagnostic code `{code}` for:\n{source}\ngot {codes:?}\n{}",
        resolve_diagnostics(source).join("; ")
    );
}

#[test]
fn removed_numeric_and_unrelated_surface_is_rejected() {
    for source in [
        "let value: BigInt = 1",
        "const value = 100n",
        "const value = (1).toLocaleString()",
        "const value = WeakRef",
    ] {
        let diagnostics = resolve_diagnostics(source);
        assert!(
            !diagnostics.is_empty(),
            "expected `{source}` to be rejected"
        );
    }
}

#[test]
fn integer_literals_adapt_to_explicit_numeric_contexts() {
    assert_resolves(
        r#"
let inferred = 1
let integer: Int = 1
let floating: Float = 1
let f32: Float.Float32 = 1
let i8: Int.Int8 = 1
let i16: Int.Int16 = 1
let i32: Int.Int32 = 1
let u8: Int.UInt8 = 1
let u16: Int.UInt16 = 1
let u32: Int.UInt32 = 1
let u64: Int.UInt64 = 1
function takesFloat(value: Float): void {}
takesFloat(1)
"#,
    );
}

#[test]
fn float_literals_do_not_assign_to_integer_types() {
    assert_code("let value: Int = 1.0", "initializer-type-mismatch");
    assert_code("let value: Int.Int8 = 1.0", "initializer-type-mismatch");
    assert_code("let value: Int.UInt64 = 1.5", "initializer-type-mismatch");
    assert_resolves(
        r#"
let value: Float.Float32 = 1.0
let widened: Float = 1.0
"#,
    );
}

#[test]
fn variables_do_not_implicitly_cross_numeric_kinds() {
    for source in [
        "let integer: Int = 1\nlet value: Float = integer",
        "let integer: Int = 1\nlet value: Int.Int8 = integer",
        "let a: Int.Int8 = 1\nlet value: Int.Int16 = a",
        "let a: Int.Int8 = 1\nlet value: Int = a",
        "let a: Int.Int8 = 1\nlet value: Float = a",
        "let a: Float.Float32 = 1.0\nlet value: Float = a",
        "let a: Float = 1.0\nlet value: Int = a",
    ] {
        assert_code(source, "initializer-type-mismatch");
    }
}

#[test]
fn numeric_mixing_and_comparison_are_rejected() {
    for expression in [
        "1 + 1.0",
        "1.0 - 1",
        "1 * 1.0",
        "1 / 1.0",
        "1 % 1.0",
        "1 ** 1.0",
        "1 < 1.0",
        "1 <= 1.0",
        "1 > 1.0",
        "1 >= 1.0",
        "1 == 1.0",
        "1 != 1.0",
        "1 === 1.0",
        "1 !== 1.0",
    ] {
        let source = format!("const value = {expression}");
        assert!(
            !resolve_diagnostics(&source).is_empty(),
            "expected `{expression}` to be rejected"
        );
    }
    for source in [
        "let a: Int.Int8 = 1\nconst value = a + 1",
        "let a: Int.Int8 = 1\nlet b: Int.Int16 = 2\nconst value = a + b",
    ] {
        let diagnostics = resolve_diagnostics(source);
        assert!(
            !diagnostics.is_empty(),
            "expected `{source}` to be rejected"
        );
    }
}

#[test]
fn numeric_operation_result_types_follow_the_spec() {
    assert_resolves(
        r#"
let integerDivision: Int = 5 / 2
let floatDivision: Float = 5.0 / 2.0
let bitwiseInt: Int = (5 & 3) | (1 << 2) | (8 >> 1) | ~1
let a: Int.Int8 = 5
let b: Int.Int8 = 2
let fixed: Int.Int8 = a + b
let fixedDiv: Int.Int8 = a / b
assertResolved()
"#
        .replace("assertResolved()\n", "")
        .as_str(),
    );
    assert_code(
        "let value: Boolean = 1.0 < 2.0\nlet bad = 1.0 & 2",
        "operator-protocol",
    );
    assert_code("const value = 1.0 & 2.0", "operator-protocol");
    assert_code("const value = 1.0 | 2.0", "operator-protocol");
    assert_code("const value = 1.0 ^ 2.0", "operator-protocol");
    assert_code("const value = 1.0 << 2", "operator-protocol");
    assert_code("const value = 1.0 >> 2", "operator-protocol");
    assert_code("const value = 1.0 >>> 2", "operator-protocol");
    assert_code("let value: Float = 1.0\nvalue &= 1", "operator-protocol");
    assert_code("const value = ~1.0", "operator-protocol");
}

#[test]
fn numeric_types_are_not_callable_or_constructible() {
    for source in [
        "const value = new Int(1)",
        "const value = Int(1)",
        "const value = new Float(1.0)",
        "const value = Float(1.0)",
    ] {
        assert!(
            !resolve_diagnostics(source).is_empty(),
            "expected `{source}` to be rejected"
        );
    }
}

#[test]
fn regexp_parse_and_constructor_follow_private_contract() {
    assert_code(r#"const value = new RegExp("a")"#, "not-constructible");
    assert_resolves(
        r#"
import type { Promise } from "std/async"
import type { Error } from "std"
const parsed: Promise<RegExp, Error> = RegExp.parse("a")
"#,
    );
}

#[test]
fn standard_library_number_contracts_are_enforced() {
    assert_resolves(
        r#"
import type { Promise } from "std/async"
import type { Optional } from "std/types"
import type { Error } from "std"
import type { Array } from "std/collections"
const parsedInt: Promise<Int, Error> = Int.parse("42")
const parsedFloat: Promise<Float, Error> = Float.parse("1.5")
const parsedRegExp: Promise<RegExp, Error> = RegExp.parse("a")
const char: Optional<Int> = "abc".charCodeAt(0)
const point: Optional<Int> = "abc".codePointAt(0)
function acceptsRegExp(value: RegExp): Int {
  return "abc".search(value)
}
function acceptsRegExpMatch(value: RegExp): Optional<Array<String> | RegExp.Match> {
  return "abc".match(value)
}
"#,
    );
    assert_code(r#"const value = "abc".search("a")"#, "argument-type");
    assert_code(r#"const value = "abc".match("a")"#, "argument-type");
    assert_code(r#"const value = "abc".matchAll("a")"#, "argument-type");
    assert_code(
        r#"const value: Int = "abc".charCodeAt(0)"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn macro_literals_and_numeric_methods_work() {
    let result = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier, IntLiteral, FloatLiteral } from "std/ast"

macro Generate(target: ClassDeclaration): ClassDeclaration[] {
  const intNode = IntLiteral.create(7)
  const floatNode = FloatLiteral.create(1.5)
  const label = `Item_${(10).toString()}_${(10).toString(16)}_float_${(10).toFloat()}_${1.9.toInt()}_${(1.0).isFinite()}_${(1.0).isNaN()}_${(1.0).isInteger()}`
  const check = intNode.toString() === "7" && floatNode.toString() === "1.5"
  return [
    ClassDeclaration.create(Identifier.create(label), []),
    ClassDeclaration.create(Identifier.create(check ? "MacroOk" : "MacroBroken"), []),
  ]
}

@Generate
class Original {}
"#,
    );
    let expanded = result.unwrap_or_else(|diagnostics| {
        panic!(
            "{}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    let names = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            tsp::ast::StatementKind::Class(class) => Some(class.name.name.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["Item_10_a_float_10_1_true_false_true", "MacroOk"]);
}
