use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tsp::ast::*;

fn temporary_project(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).expect("create temporary project");
    path
}

fn expand_ok(source: &str) -> SourceFile {
    tsp::expand(source).unwrap_or_else(|diagnostics| {
        panic!(
            "{}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

fn class_names(file: &SourceFile) -> Vec<&str> {
    file.statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn console_info_and_float_to_fixed_expand_cleanly() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Console } from "std/process"

macro Check(node: ClassDeclaration): ClassDeclaration {
  Console.info((1.233).toFixed())
  Console.warn("warning")
  Console.error("error")
  const formatted = (1.233).toFixed() === "1" && (1.233).toFixed(2) === "1.23"
  return ClassDeclaration.create(Identifier.create(formatted ? "ConsoleVerified" : "ConsoleBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert_eq!(class_names(&expanded), ["ConsoleVerified"]);
}

#[test]
fn functions_closures_classes_enums_match_and_for_loops_run_in_macros() {
    let expanded = expand_ok(
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

function bump(value: Int): Int {
  return value + 1
}

class Box {
  value: Int
  constructor(value: Int) {
    this.value = value
  }
  scaled(factor: Int): Int {
    return this.value * factor
  }
  static label(): String {
    return "Box"
  }
}

enum Color {
  Red = 0,
  Blue = 1
}

macro Check(node: ClassDeclaration): ClassDeclaration {
  const add = (x: Int) => x + 2
  const box = new Box(3)
  let total = 0
  for (let i = 0; i < 5; i++) {
    total += i
  }
  const color = match (Color.Blue) {
    Color.Red => "Red",
    Color.Blue => "Blue",
    _ => "Other"
  }
  const ok = bump(1) === 2
    && add(2) === 4
    && box.scaled(2) === 6
    && box.value === 3
    && box instanceof Box
    && Box.label() === "Box"
    && total === 10
    && color === "Blue"
  return ClassDeclaration.create(Identifier.create(ok ? "RuntimeVerified" : "RuntimeBroken"), [])
}

@Check
class Subject {}
"#,
    );
    assert!(class_names(&expanded).contains(&"RuntimeVerified"));
}

fn run_prelude_check(body: &str) -> String {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"

macro Check(node: ClassDeclaration): ClassDeclaration {
__BODY__
  return ClassDeclaration.create(Identifier.create(ok ? "PreludeVerified" : "PreludeBroken"), [])
}

@Check
class Subject {}
"#
    .replace("__BODY__", body);
    let expanded = expand_ok(&source);
    class_names(&expanded)
        .last()
        .copied()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn int_prelude_values_work() {
    let result = run_prelude_check(
        r#"
  const bounds = Int.Int8.getMinValue() === -128
    && Int.Int16.getMaxValue() === 32767
    && Int.Int32.getMinValue() === -2147483648
    && Int.UInt8.getMaxValue() === 255
    && Int.UInt16.getMaxValue() === 65535
    && Int.UInt32.getMaxValue() === 4294967295
  const parsed = Int.parse("ff", 16) === 255
    && Int.Int8.parse("-128") === -128
    && (10).toString(16) === "a"
    && (10).toFloat() === 10.0
  const converted = (42).toInt8() === 42
    && (42).toInt16() === 42
    && (42).toInt32() === 42
    && (42).toInt64() === 42
    && (42).toUInt8() === 42
    && (42).toUInt16() === 42
    && (42).toUInt32() === 42
    && (42).toUInt64() === 42
  const ok = bounds && parsed && converted
"#,
    );
    assert_eq!(result, "PreludeVerified");
}

#[test]
fn float_prelude_values_work() {
    let result = run_prelude_check(
        r#"
  const constants = Float.getNaN().isNaN()
    && !Float.getNaN().isFinite()
    && Float.getPositiveInfinity() === Float.getPositiveInfinity()
    && !Float.getPositiveInfinity().isFinite()
    && Float.getNegativeInfinity() < 0.0
    && Float.getEpsilon() > 0.0
    && Float.getMinValue() > 0.0
    && Float.getMaxValue() > 1.0e300
  const parsing = Float.Float32.getEpsilon() > 0.0 && Float.parse("1.5") === 1.5
  const formatting = (1.233).toFixed() === "1"
    && (1.233).toFixed(2) === "1.23"
    && (1.233).toExponential() === "1.233e+0"
    && (1.233).toExponential(1) === "1.2e+0"
    && (1.233).toPrecision(2) === "1.2"
  const checks = (2.0).isInteger()
    && !(1.5).isInteger()
    && (1.9).toInt() === 1
    && (1.9).toString() === "1.9"
  const ok = constants && parsing && formatting && checks
"#,
    );
    assert_eq!(result, "PreludeVerified");
}

#[test]
fn string_prelude_values_work() {
    let result = run_prelude_check(
        r#"
  const statics = String.fromCharCode(65, 66) === "AB"
    && String.fromCodePoint(128512).length === 2
    && String.fromCodePoint(128512).codePointAt(0) === 128512
    && String.raw(["a", "b"], 1) === "a1b"
  const indexing = "abc".at(1) === "b"
    && "abc".charAt(2) === "c"
    && "abc".charCodeAt(0) === 97
    && "abc".codePointAt(1) === 98
    && "abc".isWellFormed()
    && "abc".toWellFormed() === "abc"
  const searching = "abc".startsWith("ab")
    && "abc".endsWith("bc")
    && "abc".includes("b")
    && "abca".indexOf("a") === 0
    && "abca".lastIndexOf("a") === 3
  const building = "abc".slice(1) === "bc"
    && "abc".substring(0, 2) === "ab"
    && "a".concat("b", "c") === "abc"
    && "ab".repeat(2) === "abab"
    && "1".padStart(3, "0") === "001"
    && "1".padEnd(3, "0") === "100"
  const casing = "  hi  ".trim() === "hi"
    && "  hi  ".trimStart() === "hi  "
    && "  hi  ".trimEnd() === "  hi"
    && "AbC".toLowerCase() === "abc"
    && "AbC".toUpperCase() === "ABC"
    && "abc".normalize("NFC") === "abc"
    && "abc".toString() === "abc"
  const ok = statics && indexing && searching && building && casing
"#,
    );
    assert_eq!(result, "PreludeVerified");
}

#[test]
fn boolean_prelude_values_work() {
    let result = run_prelude_check(
        r#"
  const ok = true.toString() === "true" && false.toString() === "false"
"#,
    );
    assert_eq!(result, "PreludeVerified");
}

#[test]
fn error_regexp_and_process_work_in_macros() {
    let expanded = expand_ok(
        r##"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { Error } from "std"
import { Process } from "std/process"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const error = new Error("boom")
  const errorOk = error.name === "Error"
    && error.message === "boom"
    && error.toString() === "Error: boom"

  const regex = RegExp.parse("a+b", "g")
  const testOk = regex.test("aaab")
    && regex.toString() === "/a+b/g"
    && regex.source === "a+b"
    && regex.flags === "g"
    && RegExp.escape("a.b") !== "a.b"

  const exec = RegExp.parse("(a+)(b)", "g").exec("aaab")
  const execOk = exec !== undefined
    && exec.index === 0
    && exec.input === "aaab"
    && exec[0] === "aaab"
    && exec[1] === "aaa"
    && exec[2] === "b"

  const searchOk = "a1b2".search(RegExp.parse("\\d")) === 1
    && "a1b2".match(RegExp.parse("\\d", "g")).length === 2
    && "a1b2".match(RegExp.parse("\\d", "g"))[1] === "2"
  const iterateOk = "a1b2".matchAll(RegExp.parse("\\d", "g")).length === 2
    && "a1b2".replace(RegExp.parse("\\d", "g"), "#") === "a#b#"
    && "a1b2".replaceAll(RegExp.parse("\\d", "g"), "#") === "a#b#"
  const splitOk = "a,b".split(",").length === 2 && "a,b".split(",")[1] === "b"
  const regexOk = testOk && execOk && searchOk && iterateOk && splitOk

  const process = Process.getCurrentProcess()
  const processOk = process.pid > 0
    && process.getArguments().length >= 1
    && process.getCurrentWorkingDirectory().length > 0
    && process.getEnvironmentVariable("TSP_MACRO_TEST_UNSET_VARIABLE") === undefined

  const ok = errorOk && regexOk && processOk
  return ClassDeclaration.create(Identifier.create(ok ? "StdlibVerified" : "StdlibBroken"), [])
}

@Check
class Subject {}
"##,
    );
    assert_eq!(class_names(&expanded), ["StdlibVerified"]);
}

#[test]
fn process_exit_reports_macro_execution_error_instead_of_exiting() {
    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"
import { Process } from "std/process"

macro Check(node: ClassDeclaration): ClassDeclaration {
  Process.getCurrentProcess().exit(1)
  return node
}

@Check
class Subject {}
"#,
    )
    .expect_err("Process.exit must fail macro expansion");
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-execution")));
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("Process.exit")));
}

#[test]
fn invalid_int_parse_reports_macro_execution_error() {
    let diagnostics = tsp::expand(
        r#"
import type { ClassDeclaration } from "std/ast"

macro Check(node: ClassDeclaration): ClassDeclaration {
  const value = Int.parse("zz", 10)
  return node
}

@Check
class Subject {}
"#,
    )
    .expect_err("Int.parse must reject invalid digits");
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-execution")));
}

#[test]
fn macro_calls_plain_function_imported_from_another_local_module() {
    let root = temporary_project("tsp-macro-cross-module");
    fs::write(
        root.join("helpers.tsp"),
        "export function double(value: Int): Int {\n  return value * 2\n}\n",
    )
    .expect("write helpers");
    fs::write(
        root.join("macros.tsp"),
        r#"
import type { ClassDeclaration } from "std/ast"
import { ClassDeclaration, Identifier } from "std/ast"
import { double } from "./helpers"

export macro Check(node: ClassDeclaration): ClassDeclaration {
  const ok = double(21) === 42
  return ClassDeclaration.create(Identifier.create(ok ? "CrossModuleVerified" : "CrossModuleBroken"), [])
}
"#,
    )
    .expect("write macros");
    fs::write(
        root.join("main.tsp"),
        r#"
import { Check } from "./macros"

@Check
class Subject {}
"#,
    )
    .expect("write main");

    let expanded = tsp::expand_project(&root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "{}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    assert_eq!(class_names(&expanded), ["CrossModuleVerified"]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn macro_reported_diagnostics_preserve_severity_and_code() {
    let source = r#"
import type { FunctionDeclaration } from "std/ast"
import { Diagnostic, DiagnosticSeverity, useMacroContext } from "std/ast"

macro ReportWarning(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(
    Diagnostic.create("warn")
      .setSeverity(DiagnosticSeverity.Warning)
      .setCode("W1"),
  )
}

macro ReportInfo(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("info", DiagnosticSeverity.Info).setCode("I1"))
}

macro ReportError(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("error", DiagnosticSeverity.Error).setCode("E1"))
}

macro ReportSeverityRoundTrips(target: FunctionDeclaration): void {
  const context = useMacroContext()
  const warning = Diagnostic.create("seed", DiagnosticSeverity.Warning)
  const info = Diagnostic.create("seed", DiagnosticSeverity.Info)
  const error = Diagnostic.create("seed", DiagnosticSeverity.Error)
  context.report(
    Diagnostic.create("roundtrip-warning", warning.getSeverity())
      .setCode("W2"),
  )
  context.report(
    Diagnostic.create("roundtrip-info", info.getSeverity())
      .setCode("I2"),
  )
  context.report(
    Diagnostic.create("roundtrip-error")
      .setSeverity(error.getSeverity())
      .setCode("E2"),
  )
}

@ReportWarning
function WarningSubject() {}

@ReportInfo
function InfoSubject() {}

@ReportError
function ErrorSubject() {}

@ReportSeverityRoundTrips
function RoundTripSubject() {}
"#;
    let diagnostics = tsp::check(source).diagnostics;
    let find = |code: &str| {
        diagnostics
            .iter()
            .find(|entry| entry.diagnostic.code.as_deref() == Some(code))
            .map(|entry| &entry.diagnostic)
            .unwrap_or_else(|| panic!("missing diagnostic `{code}`: {diagnostics:#?}"))
    };

    let warning = find("W1");
    assert_eq!(warning.severity, tsp::DiagnosticSeverity::Warning);
    assert_eq!(warning.message, "warn");
    let info = find("I1");
    assert_eq!(info.severity, tsp::DiagnosticSeverity::Info);
    assert_eq!(info.message, "info");
    let error = find("E1");
    assert_eq!(error.severity, tsp::DiagnosticSeverity::Error);
    assert_eq!(error.message, "error");

    assert_eq!(find("W2").severity, tsp::DiagnosticSeverity::Warning);
    assert_eq!(find("I2").severity, tsp::DiagnosticSeverity::Info);
    assert_eq!(find("E2").severity, tsp::DiagnosticSeverity::Error);
}

#[test]
fn project_macro_diagnostics_preserve_severity_and_code() {
    let root = temporary_project("tsp-macro-diagnostic-severity");
    fs::write(
        root.join("main.tsp"),
        r#"
import type { FunctionDeclaration } from "std/ast"
import { Diagnostic, DiagnosticSeverity, useMacroContext } from "std/ast"

macro ReportWarning(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(
    Diagnostic.create("warn")
      .setSeverity(DiagnosticSeverity.Warning)
      .setCode("W1"),
  )
}

macro ReportInfo(target: FunctionDeclaration): void {
  const context = useMacroContext()
  context.report(Diagnostic.create("info", DiagnosticSeverity.Info).setCode("I1"))
}

@ReportWarning
function WarningSubject() {}

@ReportInfo
function InfoSubject() {}
"#,
    )
    .expect("write main");

    let expanded = tsp::expand_project(&root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "{}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    let function_names = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Function(function) => Some(function.name.name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(function_names, ["WarningSubject", "InfoSubject"]);

    let diagnostics = tsp::check_project(&root, "main.tsp").diagnostics;
    let find = |code: &str| {
        diagnostics
            .iter()
            .find(|entry| entry.diagnostic.code.as_deref() == Some(code))
            .map(|entry| &entry.diagnostic)
            .unwrap_or_else(|| panic!("missing diagnostic `{code}`: {diagnostics:#?}"))
    };
    assert_eq!(find("W1").severity, tsp::DiagnosticSeverity::Warning);
    assert_eq!(find("W1").message, "warn");
    assert_eq!(find("I1").severity, tsp::DiagnosticSeverity::Info);
    assert_eq!(find("I1").message, "info");

    let _ = fs::remove_dir_all(&root);
}
