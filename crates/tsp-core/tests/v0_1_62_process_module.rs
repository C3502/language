use tsp::stdlib::{export, module_exports, StdExportKind};

#[test]
fn process_module_exports_console_and_process() {
    let exports = module_exports("std/process").expect("std/process must have an export table");
    assert_eq!(exports.len(), 2);
    let console = export("std/process", "Console").expect("std/process must export Console");
    assert_eq!(console.name, "Console");
    assert_eq!(console.kind, StdExportKind::Value);
    assert!(console.namespace);
    assert!(!console.constructible);
    let process = export("std/process", "Process").expect("std/process must export Process");
    assert_eq!(process.name, "Process");
    assert_eq!(process.kind, StdExportKind::TypeAndValue);
    assert!(!process.namespace);
    assert!(!process.constructible);
    for (specifier, name) in [
        ("std", "Console"),
        ("std", "Process"),
        ("std/operator", "Console"),
        ("std/collections", "Console"),
        ("std/async", "Console"),
        ("std/math", "Console"),
        ("std/time", "Console"),
        ("std/encoding", "Console"),
        ("std/ast", "Console"),
    ] {
        assert!(
            export(specifier, name).is_none(),
            "{name} must not be exported from {specifier}"
        );
    }
}

#[test]
fn console_info_accepts_a_single_string_message() {
    let result = tsp::check(
        r#"
import { Console } from "std/process"

Console.info("Hello, world!")
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn console_info_resolves_through_namespace_and_aliased_imports() {
    let result = tsp::check(
        r#"
import * as Process from "std/process"
import { Console as Out } from "std/process"

Process.Console.info("first")
Out.warn("second")
Out.error("third")
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn console_log_is_removed() {
    let result = tsp::check(
        r#"
import { Console } from "std/process"

Console.log("Hello, world!")
"#,
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code() == "namespace-member-missing"),
        "{:#?}",
        result.diagnostics
    );
}

#[test]
fn console_info_rejects_wrong_arguments_and_unknown_members() {
    let cases = [
        ("Console.info(42)", "argument-type"),
        ("Console.info()", "argument-count"),
        ("Console.info(\"a\", \"b\")", "argument-count"),
        ("Console.missing(\"x\")", "namespace-member-missing"),
    ];
    for (call, code) in cases {
        let source = format!("import {{ Console }} from \"std/process\"\n{call}");
        let result = tsp::check(&source);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code() == code),
            "{call} must report {code}: {:#?}",
            result.diagnostics
        );
    }
}

#[test]
fn console_info_return_type_is_void() {
    let result = tsp::check(
        r#"
import { Console } from "std/process"

function emit(): void {
  return Console.info("done")
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn process_module_requires_an_explicit_import() {
    let result = tsp::check("Console.info(\"no import\")");
    assert!(
        !result.is_empty(),
        "Console must not be available without importing std/process"
    );
}
