//! Contract coverage for `TypeQuery`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn type_query_expression_setters_clone_and_rendering() {
    let expression = crate::identifier("value");
    let query = crate::make_node("TypeQuery", std::slice::from_ref(&expression));
    assert_eq!(query.ast_node().unwrap().kind(), AstNodeKind::TypeQuery);
    assert_runtime_eq!(
        crate::call_node(&query, "getExpression", &[]),
        expression.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&query, "toString", &[]),
        RuntimeValue::String("typeof value".into())
    );
    let copy = crate::call_node(&query, "clone", &[]).unwrap();
    let original_expression = crate::call_node(&query, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&query, "toString", &[]),
        RuntimeValue::String("typeof changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("typeof value".into())
    );

    let literal = crate::make_node("StringLiteral", &[RuntimeValue::String("a\"b".into())]);
    assert_runtime_eq!(
        crate::call_node(&query, "setExpression", std::slice::from_ref(&literal)),
        query.clone()
    );
    assert_runtime_eq!(crate::call_node(&query, "getExpression", &[]), literal);
    assert_runtime_eq!(
        crate::call_node(&query, "toString", &[]),
        RuntimeValue::String("typeof \"a\\\"b\"".into())
    );
}

#[test]
fn type_query_rejects_non_expressions_and_bad_arity() {
    crate::assert_invalid(crate::make_result("TypeQuery", &[]), "TypeQuery.create");
    crate::assert_invalid(
        crate::make_result("TypeQuery", &[crate::type_reference("NotExpression", &[])]),
        "TypeQuery.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeQuery",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "TypeQuery.create",
    );
    let query = crate::make_node("TypeQuery", &[crate::identifier("a")]);
    crate::assert_invalid(
        crate::call_node(
            &query,
            "setExpression",
            &[crate::type_reference("NotExpression", &[])],
        ),
        "TypeQuery.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&query, "getExpression", &[RuntimeValue::Undefined]),
        "TypeQuery.getExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&query, "getTarget", &[]),
        "TypeQuery",
        "getTarget",
    );
}
