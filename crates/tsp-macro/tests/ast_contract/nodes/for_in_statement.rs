//! Contract coverage for `ForInStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_for_in_statements() {
    let binding = crate::identifier_pattern("key", true);
    let expression = crate::identifier("object");
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "BreakStatement",
            &[],
        )])],
    );
    let node = crate::make_node(
        "ForInStatement",
        &[binding.clone(), expression.clone(), body.clone()],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::ForInStatement);
    assert_runtime_eq!(crate::call_node(&node, "getBinding", &[]), binding);
    assert_runtime_eq!(crate::call_node(&node, "getExpression", &[]), expression);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(
        crate::call_node(&node, "getLabel", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (let key in object) { break; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_binding = crate::call_node(&node, "getBinding", &[]).unwrap();
    let original_name = crate::call_node(&original_binding, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_name,
        "setName",
        &[RuntimeValue::String("property".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("for (let key in object) { break; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("for (let property in object) { break; }".into())
    );

    let label = crate::identifier("outer");
    crate::call_node(&node, "setLabel", std::slice::from_ref(&label)).unwrap();
    crate::call_node(
        &node,
        "setBinding",
        &[crate::make_node(
            "ArrayPattern",
            &[RuntimeValue::array(vec![
                crate::identifier_pattern("head", false),
                crate::wildcard_pattern(),
            ])],
        )],
    )
    .unwrap();
    crate::call_node(&node, "setExpression", &[crate::identifier("next")]).unwrap();
    crate::call_node(
        &node,
        "setBody",
        &[crate::make_node("ContinueStatement", &[label])],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("outer: for ([head, _] in next) continue outer;".into())
    );
}

#[test]
fn for_in_enforces_binding_pattern_subtypes_and_argument_types() {
    let node = crate::make_node(
        "ForInStatement",
        &[
            crate::identifier_pattern("key", false),
            crate::identifier("object"),
            crate::make_node("BlockStatement", &[]),
        ],
    );
    for result in [
        crate::make_result(
            "ForInStatement",
            &[
                crate::wildcard_pattern(),
                crate::identifier("o"),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForInStatement",
            &[
                crate::literal_pattern(crate::int_literal(1)),
                crate::identifier("o"),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForInStatement",
            &[
                crate::identifier_pattern("key", false),
                crate::make_node("ReturnStatement", &[]),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "ForInStatement",
            &[
                crate::identifier_pattern("key", false),
                crate::identifier("o"),
                crate::identifier("not-statement"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ForInStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setBinding", &[crate::wildcard_pattern()]),
        "ForInStatement.setBinding",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setExpression",
            &[crate::make_node("BlockStatement", &[])],
        ),
        "ForInStatement.setExpression",
    );
    assert!(matches!(
        crate::get_property(&node, "binding"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
