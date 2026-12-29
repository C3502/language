//! Contract coverage for `Annotation`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn annotation_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let expression = crate::identifier("route");
    let first = crate::int_literal(1);
    let second = crate::string_literal("api");
    let node = factory
        .create(
            "Annotation",
            &[
                expression.clone(),
                RuntimeValue::array(vec![first.clone(), second.clone()]),
            ],
        )
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::Annotation);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(
        crate::get_property(&node, "arguments"),
        RuntimeValue::array(vec![first, second])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@route(1, \"api\")".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_expression = crate::call_node(&node, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("middleware".into())],
    )
    .unwrap();
    let arguments = crate::get_property(&node, "arguments").unwrap();
    let first_argument = arguments.as_sequence().unwrap().borrow()[0].clone();
    crate::call_node(&first_argument, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@middleware(2, \"api\")".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("@route(1, \"api\")".into())
    );

    let replacement = crate::identifier("audit");
    assert_runtime_eq!(
        crate::call_node(&node, "setExpression", std::slice::from_ref(&replacement)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("@audit(2, \"api\")".into())
    );
}

#[test]
fn annotation_defaults_optional_arguments_and_invalid_usage() {
    let bare = crate::make_node("Annotation", &[crate::identifier("inline")]);
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("@inline".into())
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "arguments"),
        RuntimeValue::array(vec![])
    );

    let called = crate::make_node(
        "Annotation",
        &[crate::identifier("inline"), RuntimeValue::array(vec![])],
    );
    assert_runtime_eq!(
        crate::call_node(&called, "toString", &[]),
        RuntimeValue::String("@inline()".into())
    );
    let undefined_arguments = crate::make_node(
        "Annotation",
        &[crate::identifier("inline"), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&undefined_arguments, "toString", &[]),
        RuntimeValue::String("@inline".into())
    );

    for result in [
        crate::make_result("Annotation", &[]),
        crate::make_result(
            "Annotation",
            &[
                crate::identifier("a"),
                RuntimeValue::array(vec![]),
                RuntimeValue::Int(1),
            ],
        ),
        crate::make_result("Annotation", &[crate::type_reference("Int", &[])]),
        crate::make_result(
            "Annotation",
            &[crate::identifier("a"), RuntimeValue::String("args".into())],
        ),
        crate::make_result(
            "Annotation",
            &[
                crate::identifier("a"),
                RuntimeValue::array(vec![crate::type_reference("Int", &[])]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "Annotation.create");
    }

    crate::assert_invalid(
        crate::call_node(&bare, "setExpression", &[RuntimeValue::Int(1)]),
        "Annotation.setExpression",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getExpression", &[RuntimeValue::Int(1)]),
        "Annotation.getExpression",
    );
    assert!(matches!(
        crate::set_property(&bare, "arguments", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&bare, "getArguments", &[]),
        "Annotation",
        "getArguments",
    );
    assert!(matches!(
        crate::get_property(&bare, "expression"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
