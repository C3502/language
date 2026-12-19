use tsp::ast::StatementKind;
use tsp::project::ProjectSource;
use tsp::{check_project_sources, expand, parse, parse_syntax, Diagnostic};

fn assert_diagnostic(diagnostics: &[Diagnostic], code: &str, message: &str) {
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some(code) && diagnostic.message.contains(message)
        }),
        "expected [{code}] {message:?} in {diagnostics:#?}"
    );
}

#[test]
fn annotation_constants_count_and_preserve_utf16_code_units() {
    parse(
        r#"
const text = "é😀!"
const high = text[1]
const low = text[2]
annotation Expected {
  constructor(
    length: 4, empty: 0, highLength: 1, lowLength: 1, tail: "!",
    highMatches: true, lowMatches: true, distinct: true, distinctFromReplacement: true,
    rejoined: "😀", interpolated: "😀", codeUnitOrder: true
  ) {}
}
@Expected(
  text.length, "".length, high.length, low.length, text[3],
  high === `\uD83D`, low === `\uDE00`, high !== low, high !== "\uFFFD",
  String(high) + low, `${high}${low}`, high < low && "😀" < "\uE000"
)
class Subject {}
"#,
    )
    .expect("annotation arguments must equal their literal parameter types");
}

#[test]
fn annotation_constant_string_indices_trap() {
    for (index, message) in [
        ("2", "string index 2 is out of bounds"),
        ("1e30", "non-negative Int"),
        ("-1", "non-negative Int"),
        ("0.5", "non-negative Int"),
        (r#""0""#, "non-negative Int"),
    ] {
        let source = format!(
            r#"
annotation Expected {{ constructor(value: String) {{}} }}
@Expected("😀"[{index}])
class Subject {{}}
"#
        );
        let diagnostics = parse(&source).expect_err("invalid constant string index");
        assert_diagnostic(&diagnostics, "annotation-parameter-type", message);
    }

    let diagnostics = parse(
        r#"
annotation Expected { constructor(value: String) {} }
@Expected("😀"[0n])
class Subject {}
"#,
    )
    .expect_err("BigInt literal suffix must be rejected");
    assert!(
        diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("BigInt literals are no longer supported")),
        "{diagnostics:#?}"
    );
}

#[test]
fn compile_time_calls_preserve_code_units_across_parameters_and_results() {
    let project = [ProjectSource::new(
        "main.tsp",
        r#"
import { Evaluation, EvaluationTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
function at(text: String, index: Int): String {
  return text[index]
}

@Evaluation(EvaluationTarget.CompileTime)
function join(first: String, second: String): String {
  return `${String(first)}${second}`
}

@Evaluation(EvaluationTarget.CompileTime)
function verify(text: String): Boolean {
  const high = at(text, 1)
  const low = at(text, 2)
  return text.length === 4 && high.length === 1 && low.length === 1
    && high !== low && low !== "\uFFFD" && high[0] === high
    && at(text, 3) === "!" && join(high, low) === "\uD83D\uDE00"
}

annotation Expected { constructor(valid: true, rejoined: "😀", codeUnit: String) {} }
@Expected(verify("é😀!"), at("😀", 0) + at("😀", 1), at("😀", 0))
class Subject {}
"#,
    )];
    let diagnostics = check_project_sources(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn compile_time_string_index_at_length_traps() {
    let project = [ProjectSource::new(
        "main.tsp",
        r#"
import { Evaluation, EvaluationTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
function readPastEnd(text: String): String {
  return text[text.length]
}

annotation Expected { constructor(value: String) {} }
@Expected(readPastEnd("😀"))
class Subject {}
"#,
    )];
    let diagnostics = check_project_sources(&project)
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic)
        .collect::<Vec<_>>();
    assert_diagnostic(
        &diagnostics,
        "compile-time-evaluation",
        "string index 2 is out of bounds",
    );
}

#[test]
fn macros_can_split_and_reassemble_a_surrogate_pair() {
    let expanded = expand(
        r#"
import { ClassDeclaration, ClassDeclaration } from "std/ast"

function join(first: String, second: String): String {
  return `${String(first)}${second}`
}

macro Verify(target: ClassDeclaration): ClassDeclaration {
  const text = "é😀!"
  const high = text[1]
  const low = text[2]
  if (text.length === 4 && high.length === 1 && low.length === 1
      && high !== low && high !== "\uFFFD" && high[0] === high
      && high === `\uD83D` && low === `\uDE00` && high < low
      && text[3] === "!" && high + low === "😀" && join(high, low) === "😀") {
    return target
  }
  return ClassDeclaration.create("WrongCodeUnits", [])
}

@Verify
class Subject {}
"#,
    )
    .expect("macro must run successfully");
    assert!(expanded.statements.iter().any(|statement| {
        matches!(&statement.kind, StatementKind::Class(class) if class.name.name == "Subject")
    }));
}

#[test]
fn macro_string_indices_trap() {
    for (value, index, message) in [
        ("😀", "2", "string index 2 is out of bounds"),
        ("", "0", "string index 0 is out of bounds"),
        ("😀", "-1", "non-negative Int"),
        ("😀", "0.5", "non-negative Int"),
        ("😀", "1.0", "non-negative Int"),
        ("😀", r#""0""#, "non-negative Int"),
    ] {
        let source = format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
macro Read(target: ClassDeclaration): ClassDeclaration {{
  const text = "{value}"
  const part = text[{index}]
  return target
}}
@Read
class Subject {{}}
"#
        );
        let diagnostics = expand(&source).expect_err("invalid macro string index");
        assert_diagnostic(&diagnostics, "macro-execution", message);
    }
}

#[test]
fn lone_surrogates_are_rejected_at_utf8_source_and_ast_boundaries() {
    let diagnostics = parse_syntax(r#"const high = "\uD83D""#)
        .expect_err("the lexer requires paired surrogates in quoted literals");
    assert!(diagnostics[0].message.contains("high surrogate escape"));

    let diagnostics = expand(
        r#"
import { ClassDeclaration, Identifier } from "std/ast"
macro Read(target: ClassDeclaration): ClassDeclaration {
  const identifier = Identifier.create("😀"[0])
  return target
}
@Read
class Subject {}
"#,
    )
    .expect_err("an AST name requires valid UTF-8");
    assert_diagnostic(
        &diagnostics,
        "macro-execution",
        "unpaired UTF-16 surrogates",
    );
}
