//! Contract coverage for `IndexExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let object = crate::identifier("items");
    let index = crate::int_literal(0);
    let node = factory
        .create("IndexExpression", &[object.clone(), index.clone()])
        .unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::IndexExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getObject", &[]), object);
    assert_runtime_eq!(crate::call_node(&node, "getIndex", &[]), index);
    assert_runtime_eq!(
        crate::get_property(&node, "isOptional"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("items[0]".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let inner = crate::call_node(&node, "getObject", &[]).unwrap();
    crate::call_node(&inner, "setName", &[RuntimeValue::String("values".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("values[0]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("items[0]".into())
    );

    crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("values?.[0]".into())
    );

    let fluent = crate::call_node(&node, "setObject", &[crate::identifier("list")]).unwrap();
    assert_eq!(fluent, node);
    let fluent = crate::call_node(&node, "setIndex", &[crate::identifier("i")]).unwrap();
    assert_eq!(fluent, node);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("list?.[i]".into())
    );
}

#[test]
fn precedence_bridged_receivers_and_invalid_arguments() {
    let binary = crate::make_node(
        "BinaryExpression",
        &[
            crate::identifier("a"),
            RuntimeValue::Int(0),
            crate::identifier("b"),
        ],
    );
    let node = crate::make_node("IndexExpression", &[binary, crate::identifier("i")]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("(a == b)[i]".into())
    );

    let opaque = crate::bridged_node(AstNodeKind::Expression, "opaque[index]", 0, 13);
    let bridged = crate::make_node("IndexExpression", &[opaque, crate::identifier("i")]);
    assert_runtime_eq!(
        crate::call_node(&bridged, "toString", &[]),
        RuntimeValue::String("opaque[index][i]".into())
    );

    crate::assert_invalid(
        crate::make_result(
            "IndexExpression",
            &[
                crate::identifier("items"),
                crate::type_reference("Int", &[]),
            ],
        ),
        "IndexExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "IndexExpression",
            &[
                crate::identifier("items"),
                crate::int_literal(0),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(false),
            ],
        ),
        "IndexExpression.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "IndexExpression",
            &[
                crate::identifier("items"),
                crate::int_literal(0),
                RuntimeValue::Int(1),
            ],
        ),
        "IndexExpression.create",
    );
    crate::assert_invalid(
        crate::make_result("IndexExpression", &[crate::identifier("items")]),
        "IndexExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setIndex", &[RuntimeValue::String("i".into())]),
        "IndexExpression.setIndex",
    );
    assert!(matches!(
        crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)),
        Ok(())
    ));
    assert!(matches!(
        crate::set_property(&node, "isOptional", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getIsOptional", &[]),
        "IndexExpression",
        "getIsOptional",
    );
}
