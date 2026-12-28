use super::common::*;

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
