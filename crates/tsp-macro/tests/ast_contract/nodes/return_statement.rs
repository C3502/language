//! Contract coverage for `ReturnStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_expression_and_type_return_values() {
    let value = crate::identifier("answer");
    let node = crate::make_node("ReturnStatement", std::slice::from_ref(&value));
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ReturnStatement
    );
    assert_runtime_eq!(crate::call_node(&node, "getValue", &[]), value);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("return answer;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_value = crate::call_node(&node, "getValue", &[]).unwrap();
    crate::call_node(
        &original_value,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("return answer;".into())
    );

    let ty = crate::type_reference("Int", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setValue", std::slice::from_ref(&ty)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getValue", &[]), ty);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("return Int;".into())
    );
    crate::call_node(&node, "setValue", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getValue", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("return;".into())
    );
    let empty = crate::make_node("ReturnStatement", &[RuntimeValue::Undefined]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("return;".into())
    );
}

#[test]
fn return_rejects_non_union_values_and_extra_arguments() {
    let node = crate::make_node("ReturnStatement", &[]);
    for result in [
        crate::make_result(
            "ReturnStatement",
            &[crate::make_node("BlockStatement", &[])],
        ),
        crate::make_result("ReturnStatement", &[crate::identifier_pattern("x", false)]),
        crate::make_result("ReturnStatement", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "ReturnStatement",
            &[crate::identifier("x"), crate::identifier("y")],
        ),
    ] {
        crate::assert_invalid(result, "ReturnStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setValue",
            &[crate::make_node(
                "IfStatement",
                &[
                    crate::identifier("ok"),
                    crate::make_node("BlockStatement", &[]),
                ],
            )],
        ),
        "ReturnStatement.setValue",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getExpression", &[]),
        "ReturnStatement",
        "getExpression",
    );
    assert!(matches!(
        crate::get_property(&node, "value"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
