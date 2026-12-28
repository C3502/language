use super::common::*;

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
