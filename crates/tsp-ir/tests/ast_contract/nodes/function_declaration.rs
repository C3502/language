//! Contract coverage for `FunctionDeclaration`.

use tsp_ir::macro_ast::AstError;
use tsp_ir::{expand_model, ExpandedModel};
use tsp_sema::SemanticModel;

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::FunctionDeclaration);
}

fn expand(source: &str) -> ExpandedModel {
    let raw = SemanticModel::analyze_file("/function.tsp", source);
    assert!(raw.diagnostics().is_empty(), "{:#?}", raw.diagnostics());
    let expanded = expand_model(&raw);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    expanded
}

fn entry_text(expanded: &ExpandedModel) -> &str {
    let model = &expanded.model;
    model
        .sources()
        .get(model.modules().module(model.modules().entry).source_id)
        .text()
}

#[test]
fn declaration_identifier_aliases_update_the_rendered_source_and_clone_is_detached() {
    let expanded = expand(
        r#"import { FunctionDeclaration, Identifier, Node } from "std/ast"
macro rename(fn: FunctionDeclaration): Node {
  const detached = fn.clone()
  fn.getIdentifier()?.setName("edited")
  if ((fn.getIdentifier()?.getName() ?? "") !== "edited") { return detached }
  if ((detached.getIdentifier()?.getName() ?? "") !== "original") { return detached }
  const replacement = Identifier.create("first")
  fn.setIdentifier(replacement)
  replacement.setName("finalName")
  return fn
}
@rename
function original(): Int { return 42 }
"#,
    );
    let text = entry_text(&expanded);
    assert!(
        text.contains("function finalName(): Int { return 42 }"),
        "{text}"
    );
}

#[test]
fn optional_identifier_can_be_inserted_into_or_removed_from_default_exports() {
    for (input, operation, output) in [
        ("export default function(): Int { return 1 }", "if (fn.getIdentifier() === undefined) { fn.setIdentifier(Identifier.create(\"named\")) }", "export default function named(): Int { return 1 }"),
        ("export default function named(): Int { return 1 }", "fn.setIdentifier()", "export default function (): Int { return 1 }"),
    ] {
        let expanded = expand(&format!(r#"import {{ FunctionDeclaration, Identifier, Node }} from "std/ast"
macro rename(fn: FunctionDeclaration): Node {{
  {operation}
  return fn
}}
@rename
{input}
"#));
        let text = entry_text(&expanded);
        assert!(text.contains(output), "{text}");
    }
}

#[test]
fn declared_but_unimplemented_properties_and_bound_methods_trap_when_used() {
    for (body, operation) in [
        ("const getBody = fn.getBody\n  getBody", None),
        (
            "const getBody = fn.getBody\n  getBody()",
            Some("FunctionDeclaration.getBody"),
        ),
        ("fn.parameters", Some("FunctionDeclaration.parameters")),
        ("fn.isAsync = false", Some("FunctionDeclaration.isAsync")),
    ] {
        let source = format!(
            r#"import type {{ FunctionDeclaration }} from "std/ast"
macro inspect(fn: FunctionDeclaration): void {{
  {body}
}}
@inspect
function target(): void {{}}
"#
        );
        let raw = SemanticModel::analyze_file("/unsupported-member.tsp", &source);
        assert!(raw.diagnostics().is_empty(), "{:#?}", raw.diagnostics());
        let expanded = expand_model(&raw);
        let diagnostics = expanded.all_diagnostics();
        if let Some(operation) = operation {
            let [diagnostic] = diagnostics.as_slice() else {
                panic!("{diagnostics:#?}")
            };
            assert_eq!(diagnostic.code.as_deref(), Some("E5002"));
            assert!(diagnostic
                .message
                .contains(&AstError::unsupported(operation).to_string()));
        } else {
            assert!(diagnostics.is_empty(), "{diagnostics:#?}");
        }
    }
}
