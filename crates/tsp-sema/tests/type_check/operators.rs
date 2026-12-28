use super::common::*;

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
