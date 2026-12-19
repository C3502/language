use tsp::ast::StatementKind;
use tsp::{expand, parse, Span};

fn macro_source(body: &str) -> String {
    format!(
        r#"
import * as ast from "std/ast"
import type {{ ClassDeclaration }} from "std/ast"

function id(value: Int): Int {{ return value }}

macro Verify(target: ClassDeclaration): ClassDeclaration {{
  {body}
}}

@Verify
class Subject {{}}
"#
    )
}

fn assert_expands_to_verified(body: &str) {
    let source = macro_source(body);
    parse(&source).expect("parse macro source");
    let expanded = expand(&source).expect("expand macro source");
    assert!(expanded.statements.iter().any(|statement| {
        matches!(&statement.kind, StatementKind::Class(class) if class.name.name == "Verified")
    }));
}

#[test]
fn nullish_links_skip_the_rest_of_the_chain_and_yield_undefined() {
    assert_expands_to_verified(
        r#"
  let touched = 0
  const absent = null
  const missing = undefined
  const member = absent?.name[touched = 1](...(touched = 2)).tail
  const index = missing?.[touched = 3].method(touched = 4).tail
  const call = absent?.(touched = 5)[touched = 6].tail
  const again = (missing?.name)?.(touched = 7).tail
  const slot = [null]?.[0]?.(touched = 8).tail
  if (member === undefined && index === undefined && call === undefined
      && again === undefined && slot === undefined && touched === 0) {
    return ast.ClassDeclaration.create("Verified", [])
  }
  return target
"#,
    );
}

#[test]
fn live_links_keep_method_receivers_and_evaluate_operands_once_in_order() {
    assert_expands_to_verified(
        r#"
  let order: Int = 0
  const list = ["zero", "one"]
  const picked = list?.[order = order + 1]?.length
  const checker = ast?.useMacroContext?.()?.getTypeChecker?.()
  const count = (checker?.getSourceFile)?.()?.["getStatementCount"]?.()
  let context = ast.useMacroContext()
  const result = (context = ast.useMacroContext())?.getTypeChecker()
    .typeOf?.(context = null)
  const text = String?.(...[id?.(order = order + 1)])
  if (picked === 3 && count > 0.0 && context === null && text === "2"
      && order === 2 && ""?.length === 0 && [false]?.[0] === false) {
    return ast?.["ClassDeclaration"]?.["create"]?.("Verified", [])
  }
  return target
"#,
    );
}

#[test]
fn grouping_and_ordinary_undefined_values_preserve_source_errors() {
    for (expression, failing_source, message) in [
        (
            "(null?.a).field",
            "field",
            "undefined does not expose macro field",
        ),
        (
            "(null?.a)[0]",
            "(null?.a)[0]",
            "undefined cannot be indexed",
        ),
        ("(null?.a)()", "(null?.a)()", "macro calls must target"),
        (
            "[undefined]?.[0].field",
            "field",
            "undefined does not expose macro field",
        ),
        (
            "[undefined]?.[0]()",
            "[undefined]?.[0]()",
            "macro calls must target",
        ),
        ("0?.()", "0?.()", "macro calls must target"),
        (
            "undeclared?.(badArgument)",
            "undeclared",
            "unknown macro value",
        ),
        (
            "(null?.a)(badArgument)",
            "badArgument",
            "unknown macro value",
        ),
        ("[1]?.[badIndex]", "badIndex", "unknown macro value"),
        ("id?.(badArgument)", "badArgument", "unknown macro value"),
        (r#""x"?.[1]"#, r#""x"?.[1]"#, "out of bounds"),
        (
            "ast.useMacroContext()?.missing?.()",
            "ast.useMacroContext()?.missing?.()",
            "unknown MacroContext method",
        ),
    ] {
        let source = macro_source(&format!("const value = {expression}\n  return target"));
        parse(&source).expect("parse diagnostic case");
        let diagnostics = expand(&source).expect_err(expression);
        let start = source.find(expression).unwrap() + expression.find(failing_source).unwrap();
        let span = Span::new(start, start + failing_source.len());
        assert!(
            diagnostics
                .iter()
                .any(
                    |diagnostic| diagnostic.code.as_deref() == Some("macro-execution")
                        && diagnostic.message.contains(message)
                        && diagnostic.span == span
                ),
            "{expression}: expected {message:?} at {span:?}, got {diagnostics:?}"
        );
    }
}

#[test]
fn omitted_and_undefined_arguments_evaluate_the_default_in_the_callee() {
    let source = macro_source(
        r#"
      if (choose(1) === 1 && choose(2, undefined) === 2 && choose(1, 0) === 0) {
        return ast.ClassDeclaration.create("Verified", [])
      }
      return target
    "#,
    );
    let source = source.replace(
        "function id(",
        "function choose(first: Int, second: Int = first): Int { return second }\nfunction id(",
    );
    let expanded = expand(&source).expect("expand with default arguments");
    assert!(expanded.statements.iter().any(|statement| matches!(&statement.kind, StatementKind::Class(class) if class.name.name == "Verified")));
}
