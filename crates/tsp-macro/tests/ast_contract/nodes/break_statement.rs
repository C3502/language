//! Contract coverage for `BreakStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_break_statements() {
    let node = crate::make_node("BreakStatement", &[]);
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::BreakStatement);
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("break;".into())
    );

    let label = crate::identifier("outer");
    assert_runtime_eq!(crate::call_node(&node, "setLabel", &[label]), node.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("break outer;".into())
    );
    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_label = crate::call_node(&node, "getLabel", &[]).unwrap();
    crate::call_node(
        &original_label,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("break outer;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("break changed;".into())
    );
    crate::call_node(&node, "setLabel", &[RuntimeValue::Undefined]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("break;".into())
    );
}

#[test]
fn break_rejects_invalid_labels_arity_and_unknown_members() {
    for result in [
        crate::make_result("BreakStatement", &[crate::identifier_pattern("x", false)]),
        crate::make_result("BreakStatement", &[RuntimeValue::String("x".into())]),
        crate::make_result(
            "BreakStatement",
            &[crate::identifier("x"), crate::identifier("y")],
        ),
    ] {
        crate::assert_invalid(result, "BreakStatement.create");
    }
    let node = crate::make_node("BreakStatement", &[]);
    crate::assert_invalid(
        crate::call_node(&node, "setLabel", &[crate::type_reference("Int", &[])]),
        "BreakStatement.setLabel",
    );
    assert!(matches!(
        crate::get_property(&node, "label"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
