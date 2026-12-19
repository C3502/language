use tsp::stdlib::{export, module_exports, StdExportKind};

#[test]
fn process_module_exports_only_the_console_namespace() {
    let exports = module_exports("std/process").expect("std/process must have an export table");
    assert_eq!(exports.len(), 1);
    let console = export("std/process", "Console").expect("std/process must export Console");
    assert_eq!(console.name, "Console");
    assert_eq!(console.kind, StdExportKind::Value);
    assert!(console.namespace);
    assert!(!console.constructible);
    for (specifier, name) in [
        ("std", "Console"),
        ("std/utils", "Console"),
        ("std/operator", "Console"),
        ("std/collections", "Console"),
        ("std/async", "Console"),
        ("std/binary", "Console"),
        ("std/ast", "Console"),
    ] {
        assert!(
            export(specifier, name).is_none(),
            "{name} must not be exported from {specifier}"
        );
    }
}

#[test]
fn console_log_accepts_a_single_string_message() {
    let result = tsp::check(
        r#"
import { Console } from "std/process"

Console.log("Hello, world!")
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn console_log_resolves_through_namespace_and_aliased_imports() {
    let result = tsp::check(
        r#"
import * as Process from "std/process"
import { Console as Out } from "std/process"

Process.Console.log("first")
Out.log("second")
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn console_log_rejects_wrong_arguments_and_unknown_members() {
    let cases = [
        ("Console.log(42)", "argument-type"),
        ("Console.log()", "argument-count"),
        ("Console.log(\"a\", \"b\")", "argument-count"),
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
fn console_log_return_type_is_void() {
    let result = tsp::check(
        r#"
import { Console } from "std/process"

function emit(): void {
  return Console.log("done")
}
"#,
    );
    assert!(result.is_empty(), "{:#?}", result.diagnostics);
}

#[test]
fn process_module_requires_an_explicit_import() {
    let result = tsp::check("Console.log(\"no import\")");
    assert!(
        !result.is_empty(),
        "Console must not be available without importing std/process"
    );
}
