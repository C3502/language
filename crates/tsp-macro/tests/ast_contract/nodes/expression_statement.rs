//! Contract coverage for `ExpressionStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_expression_statements() {
    let expression = crate::identifier("run");
    let node = crate::make_node("ExpressionStatement", std::slice::from_ref(&expression));
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ExpressionStatement
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("run;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let literal = crate::int_literal(1);
    crate::call_node(&node, "setExpression", &[literal]).unwrap();
    let original_expression = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(&original_expression, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("2;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("run;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "setExpression", &[crate::int_literal(3)]),
        copy.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("3;".into())
    );
}

#[test]
fn expression_statement_rejects_non_expressions_and_extra_arguments() {
    for result in [
        crate::make_result("ExpressionStatement", &[]),
        crate::make_result(
            "ExpressionStatement",
            &[crate::make_node("BlockStatement", &[])],
        ),
        crate::make_result(
            "ExpressionStatement",
            &[crate::identifier_pattern("x", false)],
        ),
        crate::make_result("ExpressionStatement", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "ExpressionStatement",
            &[crate::identifier("x"), crate::identifier("y")],
        ),
    ] {
        crate::assert_invalid(result, "ExpressionStatement.create");
    }
    let node = crate::make_node("ExpressionStatement", &[crate::identifier("x")]);
    crate::assert_invalid(
        crate::call_node(&node, "setExpression", &[crate::type_reference("Int", &[])]),
        "ExpressionStatement.setExpression",
    );
    assert!(matches!(
        crate::get_property(&node, "expression"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
