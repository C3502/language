//! The same declared `std/ast` surface applies in each semantic phase.

use tsp_diagnostics::{Severity, Span};
use tsp_sema::SemanticModel;

fn assert_missing_node_name(source: &str) -> String {
    let model = SemanticModel::analyze_file("/contract.tsp", source);
    let diagnostics = model.diagnostics();
    let [diagnostic] = diagnostics.as_slice() else {
        panic!("expected one missing-member diagnostic, got {diagnostics:#?}");
    };
    assert_eq!(diagnostic.code.as_deref(), Some("E3043"));
    assert_eq!(diagnostic.severity, Severity::Error);
    let start = (source.find("fn.name").unwrap() + "fn.".len()) as u32;
    let entry = model.modules().module(model.modules().entry);
    assert_eq!(
        diagnostic
            .labels
            .iter()
            .find(|label| label.is_primary)
            .unwrap()
            .span,
        Span::new(entry.source_id, start, start + 4)
    );
    diagnostic.message.clone()
}

#[test]
fn node_name_is_e3043_at_the_member_in_functions_and_macros() {
    let ordinary = assert_missing_node_name(
        r#"import type { Node } from "std/ast"
function bad(fn: Node): void { fn.name }
"#,
    );
    let compiled = assert_missing_node_name(
        r#"import type { Node } from "std/ast"
macro bad(fn: Node): void { fn.name }
"#,
    );
    assert_eq!(compiled, ordinary);
    assert!(
        compiled.contains("`name`") && compiled.contains("`Node`"),
        "{compiled}"
    );
}

#[test]
fn macro_quote_interpolations_check_the_declared_receiver() {
    assert_missing_node_name(
        r#"import type { Node } from "std/ast"
macro bad(fn: Node): Node { return quote { const value = ${fn.name} } }
"#,
    );
}

#[test]
fn declared_members_typecheck_but_raw_quote_text_is_opaque() {
    let model = SemanticModel::analyze_file(
        "/contract.tsp",
        r#"import type { FunctionDeclaration, Node } from "std/ast"
macro inspect(fn: Node): Node {
  const text: String = fn.toString()
  const line: Int = fn.getSourcePosition()?.getLine() ?? 0
  return quote { fn.name; onlyInTheRawQuote; const n = ${line} }
}
macro inspectFunction(fn: FunctionDeclaration): Node {
  const name: String = fn.getIdentifier()?.getName() ?? ""
  return fn.clone()
}
"#,
    );
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
}
