//! Contract coverage for semantic `Type` runtime values.

use tsp_macro::expand_model;
use tsp_sema::SemanticModel;

#[test]
fn semantic_types_format_compare_and_compare_by_subtyping() {
    let source = r#"
import { Diagnostic, DiagnosticSeverity, FunctionDeclaration, Node, useMacroContext } from "std/ast"
import { Ordering } from "std/operator"

macro inspect(fn: FunctionDeclaration): Node {
  const checker = useMacroContext().getTypeChecker()
  const left = checker.typeOf(fn)
  const right = checker.typeOf(fn)
  if (left === undefined || right === undefined) return fn
  useMacroContext().report(
    Diagnostic.create(
      `${left.toString()}|${left.equals(right)}|${left.compareTo(right) === Ordering.Equal}`,
      DiagnosticSeverity.Info,
      "TYPE"
    )
  )
  return fn
}

@inspect
function target(value: Int): Int { return value }
"#;
    let model = SemanticModel::analyze_file("/semantic-type.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let diagnostic = expanded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.as_deref() == Some("TYPE"))
        .unwrap_or_else(|| panic!("{:#?}", expanded.all_diagnostics()));
    let mut fields = diagnostic.message.split('|');
    let rendered = fields.next().unwrap();
    assert!(
        !rendered.is_empty() && rendered.contains("Int"),
        "{rendered}"
    );
    assert_eq!(fields.collect::<Vec<_>>(), ["true", "true"]);
}
