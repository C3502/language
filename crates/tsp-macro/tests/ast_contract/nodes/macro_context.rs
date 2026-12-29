//! Contract coverage for `MacroContext`.

use tsp_macro::expand_model;
use tsp_sema::SemanticModel;

#[test]
fn get_type_checker_returns_a_real_checker_in_expansion() {
    let source = r#"
import { Node, TypeChecker, useMacroContext } from "std/ast"
macro probe(fn: Node): Node {
  const checker: TypeChecker = useMacroContext().getTypeChecker()
  return fn
}
@probe
function target(): Int { return 0 }
"#;
    let model = SemanticModel::analyze_file("/macro-context.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(
        expanded.diagnostics.is_empty(),
        "{:#?}",
        expanded.diagnostics
    );
}
