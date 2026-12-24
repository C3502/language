use std::path::Path;
use tsp_backend_js::emit_module;

fn emit(source: &str) -> String {
    emit_module(source, Path::new("in-memory-test.tsp")).unwrap()
}

#[test]
fn emits_hello_world() {
    let javascript = emit(
        r#"import { Console } from "std/process"

Console.info("Hello, world!")
"#,
    );

    assert!(
        javascript.contains(
            r#"import { stdout as __tsp_stdout, stderr as __tsp_stderr, default as __tsp_node_process } from "node:process";"#
        ),
        "missing prelude:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"const __tsp_console = {"#)
            && javascript.contains(r#"info(message) { __tsp_stdout.write(message + "\n"); }"#)
            && javascript.contains(r#"warn(message) { __tsp_stderr.write(message + "\n"); }"#)
            && javascript.contains(r#"error(message) { __tsp_stderr.write(message + "\n"); }"#),
        "missing Console binding:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"const Console = __tsp_console;"#),
        "missing Console import alias:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.info("Hello, world!");"#),
        "missing call:\n{javascript}"
    );
    assert!(
        !javascript.contains("std/process"),
        "std import was not filtered:\n{javascript}"
    );
}

#[test]
fn prelude_never_uses_shadowable_globals() {
    let javascript = emit(
        r#"import { Console } from "std/process"

Console.info("Hello, world!")
"#,
    );

    for global in ["Object", "Number(", "process.", "globalThis"] {
        assert!(
            !javascript.contains(global),
            "prelude still depends on `{global}`:\n{javascript}"
        );
    }
}

#[test]
fn prelude_terminates_the_statement_boundary() {
    for statement in [
        r#"1 + 2"#,
        r#"-1"#,
        r#"+1"#,
        r#"!true"#,
        r#"(1)"#,
        r#"(Console.info("x"))"#,
    ] {
        let source = format!(
            "import {{ Console }} from \"std/process\"\n\n{statement}\nConsole.info(\"x\")\n"
        );
        let javascript = emit(&source);
        let prelude_end = javascript
            .find("})();")
            .expect("the prelude should end with `})();`");
        assert!(
            javascript[prelude_end..].starts_with("})();\n\n"),
            "prelude is not statement-terminated:\n{javascript}"
        );
    }
}

#[test]
fn guards_every_statement_that_starts_with_an_asi_hazard() {
    // TSP requires no semicolons, but an explicit `;` splits these into two
    // statements that JavaScript automatic semicolon insertion would glue
    // together again.
    let javascript = emit(
        r#"import { Console } from "std/process"

Console.info("ok");
(Console.info("second"))
"#,
    );

    assert!(
        javascript.contains(";\n;(Console.info(\"second\"));"),
        "a parenthesised statement was not separated from the previous statement:\n{javascript}"
    );
}

#[test]
fn internal_stdout_binding_avoids_every_syntax_tree_identifier() {
    let javascript = emit(
        r#"import { Console } from "std/process"

const __tsp_stdout: Int = 1
const __tsp_stdout_1: Int = 2
function use(__tsp_stdout_2: Int): Int {
  return __tsp_stdout + __tsp_stdout_1 + __tsp_stdout_2
}

Console.info(use(3))
"#,
    );

    assert!(
        javascript.contains(
            r#"import { stdout as __tsp_stdout_3, stderr as __tsp_stderr, default as __tsp_node_process } from "node:process";"#
        ),
        "internal binding collided with a user identifier:\n{javascript}"
    );
}

#[test]
fn avoids_the_console_prelude_without_a_process_import() {
    let javascript = emit(
        r#"export const Console: Int = 1
export const sum = Console + 1
"#,
    );

    assert!(!javascript.contains("process.stdout"), "{javascript}");
    assert!(!javascript.contains("node:process"), "{javascript}");
    assert!(
        javascript.contains("export const Console = 1n;"),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"export const sum = __tsp_binop("+", Console, 1n);"#),
        "{javascript}"
    );
}

#[test]
fn does_not_inject_the_prelude_for_a_type_only_process_import() {
    let javascript = emit(
        r#"import type { Console } from "std/process"

export const value: Int = 1
"#,
    );

    assert!(!javascript.contains("node:process"), "{javascript}");
    assert!(
        javascript.contains("export const value = 1n;"),
        "{javascript}"
    );
}

#[test]
fn emits_undefined_as_void_zero() {
    let javascript = emit(
        r#"const undefined: Int = 1
export const missing = undefined
"#,
    );

    assert!(
        javascript.contains("const missing = void 0;"),
        "undefined literal was not emitted as `void 0`:\n{javascript}"
    );
}

#[test]
fn rejects_reserved_binding_names() {
    for (source, name) in [
        ("export const package: Int = 1\n", "package"),
        ("export const eval: Int = 1\n", "eval"),
        ("export const arguments: Int = 1\n", "arguments"),
        ("export let package: Int = 1\n", "package"),
        ("export function package(): void {}\n", "package"),
        ("export function eval(): void {}\n", "eval"),
        ("export function arguments(): void {}\n", "arguments"),
        (
            "export function f(package: Int): Int { return package }\n",
            "package",
        ),
        (
            "export function f(eval: Int): Int { return eval }\n",
            "eval",
        ),
        (
            "export function f(arguments: Int): Int { return arguments }\n",
            "arguments",
        ),
        ("export const value = package\n", "package"),
    ] {
        let diagnostics = emit_module(source, Path::new("reserved-binding.tsp")).unwrap_err();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref()
                    == Some("backend-reserved-js-binding")
                    && diagnostic.message.contains(name)),
            "expected a reserved-binding diagnostic for `{name}`, got {diagnostics:?}"
        );
    }
}

#[test]
fn reserved_binding_diagnostics_carry_spans() {
    let source = "const package: Int = 1\nexport const value = package\n";
    let diagnostics = emit_module(source, Path::new("reserved-span.tsp")).unwrap_err();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("backend-reserved-js-binding"))
        .expect("expected a reserved-binding diagnostic");

    assert_eq!(diagnostic.line_column(source), (1, 7));
}

#[test]
fn erases_compile_time_only_declarations() {
    let javascript = emit(
        r#"import type { ClassDeclaration } from "std/ast"
import type { FunctionDeclaration } from "std/ast"
import { Console } from "std/process"

annotation Marker {}
interface Shape { area(): Int }
type Alias = Shape
declare global { }
export interface Exported {}
export type ExportedAlias = Int

macro Identity(target: FunctionDeclaration): FunctionDeclaration {
  return target
}

@Marker
@Identity
export function main(): void {
  Console.info("Hello, world!")
}
"#,
    );

    for erased in [
        "annotation",
        "interface",
        "type ",
        "declare global",
        "macro",
        "std/ast",
        "Marker",
        "Identity",
    ] {
        assert!(
            !javascript.contains(erased),
            "`{erased}` should have been erased:\n{javascript}"
        );
    }
    assert!(
        javascript.contains("function main() {"),
        "runtime function was dropped:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.info("Hello, world!");"#),
        "runtime call was dropped:\n{javascript}"
    );
}

#[test]
fn emits_functions_variables_and_conditionals() {
    let javascript = emit(
        r#"import { Console } from "std/process"

let count: Int = 1
const greeting: String = "Hi"

function greet(name: String): String {
  if (name === greeting) {
    return "same"
  } else {
    return name
  }
}

export function total(): Int {
  return count + 2 * 3
}

Console.info(greet(greeting))
"#,
    );

    assert!(javascript.contains(r#"let count = 1n;"#), "{javascript}");
    assert!(
        javascript.contains(r#"const greeting = "Hi";"#),
        "{javascript}"
    );
    assert!(
        javascript.contains("function greet(name) {"),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"if (__tsp_binop("===", name, greeting)) {"#),
        "{javascript}"
    );
    assert!(javascript.contains(r#"return "same";"#), "{javascript}");
    assert!(
        javascript.contains("export function total() {"),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"return __tsp_binop("+", count, __tsp_binop("*", 2n, 3n));"#),
        "{javascript}"
    );
}

#[test]
fn emits_strict_equality_for_both_equality_operators() {
    let javascript = emit(
        r#"export const equal: Boolean = 1 == "1"
export const notEqual: Boolean = 1 != "1"
export const strictEqual: Boolean = 1 === 1
export const strictNotEqual: Boolean = 1 !== 2
"#,
    );

    assert!(
        javascript.contains(r#"export const equal = __tsp_binop("===", 1n, "1");"#),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"export const notEqual = __tsp_binop("!==", 1n, "1");"#),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"export const strictEqual = __tsp_binop("===", 1n, 1n);"#),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"export const strictNotEqual = __tsp_binop("!==", 1n, 2n);"#),
        "{javascript}"
    );
}

#[test]
fn rejects_unsupported_statement() {
    let source = "import fallback from \"./mod\"\nfallback()\n";
    let diagnostics = emit_module(source, Path::new("unsupported-statement.tsp")).unwrap_err();

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code.as_deref(), Some("backend-unsupported"));
    assert!(
        diagnostics[0].message.contains("默认导入"),
        "{}",
        diagnostics[0].message
    );
    assert_eq!(diagnostics[0].line_column(source), (1, 1));
}

#[test]
fn emits_dynamic_import_as_host_dynamic_import_for_single_files() {
    let emitted = emit_module(
        "const module = import(\"./runtime\")\n",
        Path::new("dynamic-import.tsp"),
    )
    .expect("single-file dynamic import should emit a host import()");
    assert!(emitted.contains("import(\"./runtime\")"), "{emitted}");
}

#[test]
fn rejects_unknown_std_import() {
    let diagnostics = emit_module(
        r#"import { readFile } from "std/process"

Console.info(readFile)
"#,
        Path::new("unknown-import.tsp"),
    )
    .unwrap_err();

    assert_eq!(diagnostics[0].code.as_deref(), Some("backend-unsupported"));
    assert!(
        diagnostics[0].message.contains("readFile"),
        "{}",
        diagnostics[0].message
    );
}

#[test]
fn rejects_source_that_differs_from_the_file_on_disk() {
    let path = std::env::temp_dir().join(format!(
        "tsp-backend-js-mismatch-{}.tsp",
        std::process::id()
    ));
    std::fs::write(&path, "const onDisk: Int = 1\n").expect("should write the fixture");

    let diagnostics = emit_module("const inMemory: Int = 2\n", &path).unwrap_err();
    let _ = std::fs::remove_file(&path);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code.as_deref(), Some("project-load"));
}

#[test]
fn reports_unreadable_paths_instead_of_falling_back() {
    let directory =
        std::env::temp_dir().join(format!("tsp-backend-js-directory-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("should create the fixture directory");

    let result = emit_module("const value: Int = 1\n", &directory);
    let _ = std::fs::remove_dir(&directory);

    // Reading a directory never reports `NotFound`, so the backend must not
    // silently fall back to in-memory expansion.
    let diagnostics = result.expect_err("reading a directory should fail");
    assert_eq!(diagnostics[0].code.as_deref(), Some("project-load"));
}
