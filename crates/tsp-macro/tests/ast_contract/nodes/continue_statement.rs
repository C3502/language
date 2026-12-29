//! Contract coverage for `ContinueStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_continue_statements() {
    let node = crate::make_node("ContinueStatement", &[]);
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ContinueStatement
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("continue;".into())
    );

    let label = crate::identifier("events");
    assert_runtime_eq!(crate::call_node(&node, "setLabel", &[label]), node.clone());
    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_label = crate::call_node(&node, "getLabel", &[]).unwrap();
    crate::call_node(
        &original_label,
        "setName",
        &[RuntimeValue::String("renamed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("continue events;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("continue renamed;".into())
    );
    crate::call_node(&node, "setLabel", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("continue;".into())
    );
}

#[test]
fn continue_rejects_invalid_labels_and_extra_arguments() {
    for result in [
        crate::make_result("ContinueStatement", &[crate::wildcard_pattern()]),
        crate::make_result(
            "ContinueStatement",
            &[crate::identifier("one"), crate::identifier("two")],
        ),
        crate::make_result("ContinueStatement", &[RuntimeValue::Bool(true)]),
    ] {
        crate::assert_invalid(result, "ContinueStatement.create");
    }
    let node = crate::make_node("ContinueStatement", &[RuntimeValue::Undefined]);
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setLabel",
            &[crate::make_node("BlockStatement", &[])],
        ),
        "ContinueStatement.setLabel",
    );
    assert!(matches!(
        crate::get_property(&node, "target"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
