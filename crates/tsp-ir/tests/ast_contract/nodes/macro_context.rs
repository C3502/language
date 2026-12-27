//! Contract coverage for `MacroContext`.

use tsp_ir::expand_model;
use tsp_ir::macro_ast::AstError;
use tsp_sema::SemanticModel;

#[test]
fn type_checker_remains_unsupported() {
    let source = r#"
import { Node, useMacroContext } from "std/ast"
macro probe(fn: Node): Node {
  useMacroContext().getTypeChecker()
  return fn
}
@probe
function target(): Int { return 0 }
"#;
    let model = SemanticModel::analyze_file("/macro-context.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(
        expanded.diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E5002")
                && diagnostic
                    .message
                    .contains(&AstError::unsupported("MacroContext.getTypeChecker").to_string())
        }),
        "{:#?}",
        expanded.all_diagnostics()
    );
}
