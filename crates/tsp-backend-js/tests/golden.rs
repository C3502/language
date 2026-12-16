use std::path::Path;
use tsp_backend_js::emit_module;

fn emit(source: &str) -> String {
    emit_module(source, Path::new("in-memory-test.tsp")).unwrap()
}

#[test]
fn emits_hello_world() {
    let javascript = emit(
        r#"import { Console } from "std/process"

Console.log("Hello, world!")
"#,
    );

    assert!(
        javascript.contains(r#"import { stdout as __tsp_stdout } from "node:process";"#),
        "missing prelude:\n{javascript}"
    );
    assert!(
        javascript.contains(
            r#"const Console = { log(message) { __tsp_stdout.write(message + "\n") } };"#
        ),
        "missing Console binding:\n{javascript}"
    );
    assert!(
        javascript.contains(r#"Console.log("Hello, world!");"#),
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

Console.log("Hello, world!")
"#,
    );

    for global in ["Object", "String(", "process.stdout"] {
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
        r#"(Console.log("x"))"#,
    ] {
        let source = format!("import {{ Console }} from \"std/process\"\n\n{statement}\n");
        let javascript = emit(&source);
        let prelude_end = javascript
            .find("};")
            .expect("the prelude should end with `};`");
        assert!(
            javascript[prelude_end..].starts_with("};\n\n"),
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

Console.log("ok");
(1 + 2)
"#,
    );

    assert!(
        javascript.contains(";\n;((1 + 2));"),
        "a parenthesised statement was not separated from the previous statement:\n{javascript}"
    );
}

#[test]
fn internal_stdout_binding_avoids_every_syntax_tree_identifier() {
    let javascript = emit(
        r#"import { Console } from "std/process"

const __tsp_stdout: Number = 1
const __tsp_stdout_1: Number = 2
function use(__tsp_stdout_2: Number): Number {
  return __tsp_stdout + __tsp_stdout_1 + __tsp_stdout_2
}

Console.log(use(3))
"#,
    );

    assert!(
        javascript.contains(r#"import { stdout as __tsp_stdout_3 } from "node:process";"#),
        "internal binding collided with a user identifier:\n{javascript}"
    );
}

#[test]
fn avoids_the_console_prelude_without_a_process_import() {
    let javascript = emit(
        r#"const Console: Number = 1
Console + 1
"#,
    );

    assert!(!javascript.contains("process.stdout"), "{javascript}");
    assert!(!javascript.contains("node:process"), "{javascript}");
    assert!(javascript.contains("const Console = 1;"), "{javascript}");
    assert!(javascript.contains("(Console + 1);"), "{javascript}");
}

#[test]
fn does_not_inject_the_prelude_for_a_type_only_process_import() {
    let javascript = emit(
        r#"import type { Console } from "std/process"

const value: Number = 1
"#,
    );

    assert!(!javascript.contains("node:process"), "{javascript}");
    assert!(javascript.contains("const value = 1;"), "{javascript}");
}

#[test]
fn emits_undefined_as_void_zero() {
    let javascript = emit(
        r#"const undefined: Number = 1
const missing = undefined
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
        ("const package: Number = 1\n", "package"),
        ("const eval: Number = 1\n", "eval"),
        ("const arguments: Number = 1\n", "arguments"),
        ("let package: Number = 1\n", "package"),
        ("function package(): void {}\n", "package"),
        ("function eval(): void {}\n", "eval"),
        ("function arguments(): void {}\n", "arguments"),
        (
            "function f(package: Number): Number { return package }\n",
            "package",
        ),
        ("function f(eval: Number): Number { return eval }\n", "eval"),
        (
            "function f(arguments: Number): Number { return arguments }\n",
            "arguments",
        ),
        ("const value = package\n", "package"),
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
    let source = "const package: Number = 1\n";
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
interface Shape { area(): Number }
type Alias = Shape
declare global { }
export interface Exported {}
export type ExportedAlias = Number

macro Identity(target: FunctionDeclaration): FunctionDeclaration {
  return target
}

@Marker
@Identity
function main(): void {
  Console.log("Hello, world!")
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
        javascript.contains(r#"Console.log("Hello, world!");"#),
        "runtime call was dropped:\n{javascript}"
    );
}

#[test]
fn emits_functions_variables_and_conditionals() {
    let javascript = emit(
        r#"import { Console } from "std/process"

let count: Number = 1
const greeting: String = "Hi"

function greet(name: String): String {
  if (name === greeting) {
    return "same"
  } else {
    return name
  }
}

export function total(): Number {
  return count + 2 * 3
}

Console.log(greet(greeting))
"#,
    );

    assert!(javascript.contains(r#"let count = 1;"#), "{javascript}");
    assert!(
        javascript.contains(r#"const greeting = "Hi";"#),
        "{javascript}"
    );
    assert!(
        javascript.contains("function greet(name) {"),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"if ((name === greeting)) {"#),
        "{javascript}"
    );
    assert!(javascript.contains(r#"return "same";"#), "{javascript}");
    assert!(
        javascript.contains("export function total() {"),
        "{javascript}"
    );
    assert!(
        javascript.contains("return (count + (2 * 3));"),
        "{javascript}"
    );
}

#[test]
fn emits_strict_equality_for_both_equality_operators() {
    let javascript = emit(
        r#"const equal: Boolean = 1 == "1"
const notEqual: Boolean = 1 != "1"
const strictEqual: Boolean = 1 === 1
const strictNotEqual: Boolean = 1 !== 2
"#,
    );

    assert!(
        javascript.contains(r#"const equal = (1 === "1");"#),
        "{javascript}"
    );
    assert!(
        javascript.contains(r#"const notEqual = (1 !== "1");"#),
        "{javascript}"
    );
    assert!(
        javascript.contains("const strictEqual = (1 === 1);"),
        "{javascript}"
    );
    assert!(
        javascript.contains("const strictNotEqual = (1 !== 2);"),
        "{javascript}"
    );
}

#[test]
fn rejects_unsupported_statement() {
    let source = "import fallback from \"./mod\"\n";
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
fn rejects_unsupported_expression() {
    let diagnostics = emit_module(
        "const module = import(\"./runtime\")\n",
        Path::new("new-expression.tsp"),
    )
    .unwrap_err();

    assert_eq!(diagnostics[0].code.as_deref(), Some("backend-unsupported"));
    assert!(
        diagnostics[0].message.contains("import"),
        "{}",
        diagnostics[0].message
    );
}

#[test]
fn rejects_unknown_std_import() {
    let diagnostics = emit_module(
        r#"import { readFile } from "std/process"

Console.log("x")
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
    std::fs::write(&path, "const onDisk: Number = 1\n").expect("should write the fixture");

    let diagnostics = emit_module("const inMemory: Number = 2\n", &path).unwrap_err();
    let _ = std::fs::remove_file(&path);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code.as_deref(), Some("project-load"));
}

#[test]
fn reports_unreadable_paths_instead_of_falling_back() {
    let directory =
        std::env::temp_dir().join(format!("tsp-backend-js-directory-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("should create the fixture directory");

    let result = emit_module("const value: Number = 1\n", &directory);
    let _ = std::fs::remove_dir(&directory);

    // Reading a directory never reports `NotFound`, so the backend must not
    // silently fall back to in-memory expansion.
    let diagnostics = result.expect_err("reading a directory should fail");
    assert_eq!(diagnostics[0].code.as_deref(), Some("project-load"));
}
