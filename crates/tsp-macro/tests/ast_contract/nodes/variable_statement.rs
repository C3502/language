//! Contract coverage for `VariableStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_variable_statements() {
    let pattern = crate::identifier_pattern("value", false);
    let ty = crate::type_reference("Int", &[]);
    let initializer = crate::identifier("seed");
    let node = crate::make_node(
        "VariableStatement",
        &[
            RuntimeValue::Int(0),
            pattern.clone(),
            ty.clone(),
            initializer.clone(),
        ],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::VariableStatement
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getVariableKind", &[]),
        RuntimeValue::Int(0)
    );
    assert_runtime_eq!(crate::call_node(&node, "getPattern", &[]), pattern);
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), ty);
    assert_runtime_eq!(crate::call_node(&node, "getInitializer", &[]), initializer);
    assert_runtime_eq!(
        crate::get_property(&node, "isAwait"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isExported"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("let value: Int = seed;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_pattern = crate::call_node(&node, "getPattern", &[]).unwrap();
    let original_identifier = crate::call_node(&original_pattern, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_identifier,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("let changed: Int = seed;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("let value: Int = seed;".into())
    );

    assert_runtime_eq!(
        crate::call_node(&node, "setVariableKind", &[RuntimeValue::Int(2)]),
        node.clone()
    );
    crate::set_property(&node, "isAwait", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    crate::call_node(&node, "setType", &[]).unwrap();
    crate::call_node(
        &node,
        "setPattern",
        &[crate::make_node(
            "ArrayPattern",
            &[RuntimeValue::array(vec![crate::wildcard_pattern()])],
        )],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export await using [_] = seed;".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getType", &[]),
        RuntimeValue::Undefined
    );
    crate::call_node(&node, "setInitializer", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getInitializer", &[]),
        RuntimeValue::Undefined
    );
}

#[test]
fn variable_accepts_binding_patterns_and_rejects_incompatible_nodes() {
    let array = crate::make_node(
        "ArrayPattern",
        &[RuntimeValue::array(vec![crate::identifier_pattern(
            "head", false,
        )])],
    );
    let node = crate::make_node("VariableStatement", &[RuntimeValue::Int(1), array]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("const [head];".into())
    );
    for result in [
        crate::make_result("VariableStatement", &[RuntimeValue::Int(0)]),
        crate::make_result(
            "VariableStatement",
            &[RuntimeValue::Int(3), crate::identifier_pattern("x", false)],
        ),
        crate::make_result(
            "VariableStatement",
            &[RuntimeValue::Int(0), crate::wildcard_pattern()],
        ),
        crate::make_result(
            "VariableStatement",
            &[
                RuntimeValue::Int(0),
                crate::literal_pattern(crate::int_literal(1)),
            ],
        ),
        crate::make_result(
            "VariableStatement",
            &[RuntimeValue::Int(0), crate::identifier("x")],
        ),
        crate::make_result(
            "VariableStatement",
            &[
                RuntimeValue::Int(0),
                crate::identifier_pattern("x", false),
                crate::identifier("not-a-type"),
            ],
        ),
        crate::make_result(
            "VariableStatement",
            &[
                RuntimeValue::Int(0),
                crate::identifier_pattern("x", false),
                RuntimeValue::Undefined,
                crate::identifier_pattern("not-an-expression", false),
            ],
        ),
    ] {
        crate::assert_invalid(result, "VariableStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setVariableKind", &[RuntimeValue::Int(4)]),
        "VariableStatement.setVariableKind",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setPattern", &[crate::wildcard_pattern()]),
        "VariableStatement.setPattern",
    );
    assert!(matches!(
        crate::set_property(&node, "isExported", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::get_property(&node, "value"),
        "VariableStatement",
        "value",
    );
}
