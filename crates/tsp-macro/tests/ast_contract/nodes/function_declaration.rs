//! Contract coverage for `FunctionDeclaration`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::{expand_model, ExpandedModel, RuntimeValue};
use tsp_sema::SemanticModel;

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
fn function_declaration_factory_exposes_every_declared_member() {
    let identifier = crate::identifier("Compute");
    let type_identifier = crate::identifier("T");
    let type_parameter = crate::make_node("TypeParameter", std::slice::from_ref(&type_identifier));
    let value = crate::identifier("value");
    let pattern = crate::make_node(
        "IdentifierPattern",
        &[value.clone(), RuntimeValue::Bool(false)],
    );
    let parameter = crate::make_node("Parameter", &[pattern, crate::type_reference("Int", &[])]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            std::slice::from_ref(&value),
        )])],
    );
    let node = crate::make_node(
        "FunctionDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(vec![parameter]),
            body,
            RuntimeValue::array(vec![type_parameter]),
        ],
    );

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::FunctionDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_eq!(
        crate::call_node(&node, "getBody", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::BlockStatement
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("function Compute<T>(value: Int) { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(
        &type_identifier,
        "setName",
        &[RuntimeValue::String("U".into())],
    )
    .unwrap();
    crate::call_node(&value, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("function Changed<U>(changed: Int) { return changed; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("function Compute<T>(value: Int) { return value; }".into())
    );

    let return_type = crate::type_reference("Int", &[]);
    crate::call_node(&node, "setReturnType", std::slice::from_ref(&return_type)).unwrap();
    crate::set_property(&node, "isAsync", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isGenerator", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isDefaultExport", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getReturnType", &[]), return_type);
    assert_eq!(
        crate::get_property(&node, "parameters")
            .unwrap()
            .as_sequence()
            .unwrap()
            .borrow()
            .len(),
        1
    );
    assert_eq!(
        crate::get_property(&node, "typeParameters")
            .unwrap()
            .as_sequence()
            .unwrap()
            .borrow()
            .len(),
        1
    );
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAsync"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isGenerator"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "export default async function* Changed<U>(changed: Int): Int { return changed; }"
                .into()
        )
    );

    crate::call_node(&node, "setReturnType", &[]).unwrap();
    crate::call_node(&node, "setBody", &[]).unwrap();
    crate::call_node(&node, "setIdentifier", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export default async function*<U>(changed: Int);".into())
    );
}

#[test]
fn function_declaration_validates_factory_member_and_unknown_usage() {
    for result in [
        crate::make_result(
            "FunctionDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::String("not-effects".into()),
            ],
        ),
        crate::make_result(
            "FunctionDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "FunctionDeclaration",
            &[RuntimeValue::String("name".into())],
        ),
        crate::make_result(
            "FunctionDeclaration",
            &[RuntimeValue::Undefined, crate::identifier("not-parameters")],
        ),
        crate::make_result(
            "FunctionDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-a-block"),
            ],
        ),
        crate::make_result(
            "FunctionDeclaration",
            &[
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-type-parameters"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "FunctionDeclaration.create");
    }
    let node = crate::make_node("FunctionDeclaration", &[]);
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setIdentifier",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "FunctionDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::identifier("not-a-type")]),
        "FunctionDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("not-a-block")]),
        "FunctionDeclaration.setBody",
    );
    assert!(matches!(
        crate::set_property(&node, "isAsync", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getParameters", &[]),
        "FunctionDeclaration",
        "getParameters",
    );
}
