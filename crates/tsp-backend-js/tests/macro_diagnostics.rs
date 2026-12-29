use tsp_diagnostics::{render_all, Severity};
use tsp_sema::SemanticModel;

mod common;
use common::compile_model_with_macros;

#[test]
fn macro_generated_errors_resolve_against_authored_sources() {
    let path = "/macro-generated-error.tsp";
    let source = r#"import { FunctionDeclaration, Node } from "std/ast"

macro generate(fn: FunctionDeclaration): Node {
  return quote {
    function generated(): Int {
      return "bad"
    }
  }
}

@generate
function target(): Int { return 1 }
"#;
    let model = SemanticModel::analyze_file(path, source);
    assert!(!model.has_errors(), "{:#?}", model.diagnostics());

    let output = compile_model_with_macros(&model);
    assert!(output.diagnostics.has_errors());
    let diagnostics = output.diagnostics.into_vec();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == Severity::Error)
        .unwrap_or_else(|| panic!("missing macro error: {diagnostics:#?}"));
    let span = diagnostic
        .labels
        .iter()
        .find(|label| label.is_primary)
        .map(|label| label.span)
        .unwrap_or_else(|| panic!("missing primary label: {diagnostic:#?}"));
    let file = model
        .sources()
        .try_get(span.source)
        .unwrap_or_else(|| panic!("diagnostic source id is not in authored sources"));
    assert_eq!(file.path(), path);
    let highlighted = file.slice(span);
    assert!(
        highlighted.contains("@generate") && highlighted.contains("function target"),
        "macro-generated error did not map to its invocation: {highlighted:?}"
    );
    let rendered = render_all(&diagnostics, model.sources());
    assert!(rendered.contains(path), "{rendered}");
}
