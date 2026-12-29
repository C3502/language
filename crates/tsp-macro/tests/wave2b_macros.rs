use tsp_ir::lower_program;
use tsp_macro::{eval_named, expand_file_with_target, EvalCapabilities, RuntimeValue};
use tsp_sema::{ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget};

const HOST: CompilationTarget = CompilationTarget {
    platform: PlatformTarget::MacOS,
    architecture: ArchitectureTarget::X64,
    evaluation: EvaluationPhase::Runtime,
};

fn expect_main(source: &str, expected: i64) {
    let expanded = expand_file_with_target("main.tsp", source, HOST);
    assert!(!expanded.has_errors(), "{:?}", expanded.all_diagnostics());
    let program = lower_program(&expanded.model);
    assert!(
        !program.diagnostics.has_errors(),
        "{:?}",
        program.diagnostics
    );
    let value = eval_named(
        &program,
        "main",
        Vec::new(),
        EvalCapabilities::compile_time(),
    )
    .unwrap();
    assert_eq!(value, RuntimeValue::Int(expected));
}

#[test]
fn quote_locals_are_hygienic() {
    expect_main(
        r#"
import { Node } from "std/ast"
macro probe(body: Node): Node { return quote { { const x: Int = 1; ${body} } } }
function main(): Int {
  const x: Int = 5;
  @probe
  return x;
}
"#,
        5,
    );
}

#[test]
fn quote_splice_preserves_caller_tmp() {
    expect_main(
        r#"
import { Node } from "std/ast"
macro probe(body: Node): Node { return quote { { const tmp: Int = 10; ${body} } } }
function main(): Int {
  const tmp: Int = 3;
  let y: Int = 0;
  @probe
  y = tmp;
  return y;
}
"#,
        3,
    );
}

#[test]
fn cross_module_private_helper_works() {
    let fs = tsp_sema::MemoryFs::new()
        .with(
            "main.tsp",
            r#"
import { gen } from "./macros";
@gen
function foo(): Int { return 0 }
function helper(): Int { return 999 }
function main(): Int { return foo() + helper(); }
"#,
        )
        .with(
            "macros.tsp",
            r#"
import { FunctionDeclaration, Node } from "std/ast";
function helper(): Int { return 7; }
export macro gen(fn: FunctionDeclaration): Node {
  return quote { function ${fn.getIdentifier()?.getName() ?? ""}(): Int { return helper() } }
}
"#,
        );
    let model = tsp_sema::SemanticModel::analyze_project_with_target("main.tsp", &fs, HOST);
    let expanded = tsp_macro::expand_model(&model);
    assert!(!expanded.has_errors(), "{:?}", expanded.all_diagnostics());
    let program = lower_program(&expanded.model);
    let value = eval_named(
        &program,
        "main",
        Vec::new(),
        EvalCapabilities::compile_time(),
    )
    .unwrap();
    assert_eq!(value, RuntimeValue::Int(1006));
}

#[test]
fn same_module_macro_reference_avoids_local_capture() {
    expect_main(
        r#"
import { FunctionDeclaration, Node } from "std/ast"
function helper(): Int { return 7 }
macro gen(fn: FunctionDeclaration): Node { return quote { function ${fn.getIdentifier()?.getName() ?? ""}(): Int { return helper() } } }
@gen
function foo(): Int { return 0 }
function main(): Int { const helper: Int = 999; return foo(); }
"#,
        7,
    );
}

#[test]
fn cross_module_imported_helper_works() {
    let fs = tsp_sema::MemoryFs::new()
        .with(
            "main.tsp",
            r#"
import { gen } from "./macros";
@gen
function foo(): Int { return 0 }
function main(): Int { return foo(); }
"#,
        )
        .with(
            "macros.tsp",
            r#"
import { FunctionDeclaration, Node } from "std/ast";
import { helper } from "./util";
export macro gen(fn: FunctionDeclaration): Node { return quote { function ${fn.getIdentifier()?.getName() ?? ""}(): Int { return helper() } } }
"#,
        )
        .with("util.tsp", "export function helper(): Int { return 11; }");
    let model = tsp_sema::SemanticModel::analyze_project_with_target("main.tsp", &fs, HOST);
    let expanded = tsp_macro::expand_model(&model);
    assert!(!expanded.has_errors(), "{:?}", expanded.all_diagnostics());
    let program = lower_program(&expanded.model);
    let value = eval_named(
        &program,
        "main",
        Vec::new(),
        EvalCapabilities::compile_time(),
    )
    .unwrap();
    assert_eq!(value, RuntimeValue::Int(11));
}

#[test]
fn quote_local_without_semicolon_is_hygienic() {
    expect_main(
        r#"
import { Node } from "std/ast"
macro probe(body: Node): Node { return quote { { const x: Int = 1
${body}
return x } } }
function main(): Int {
  const x: Int = 5
  @probe
  return x
}
"#,
        5,
    );
}

#[test]
fn quote_loop_and_arrow_locals_are_hygienic() {
    expect_main(
        r#"
import { Node } from "std/ast"
macro probe(_x: Node): Node { return quote { { const i: Int = 9; let sum: Int = 0; for (let i = 0; i < 1; i++) { sum = sum + i } const f = (i: Int) => i + 1; return sum + f(i) } } }
function main(): Int { const i: Int = 5; @probe return i; }
"#,
        10,
    );
}
