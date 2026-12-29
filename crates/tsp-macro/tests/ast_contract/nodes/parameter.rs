//! Contract coverage for `Parameter`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn parameter_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let pattern = crate::identifier_pattern("value", false);
    let type_node = crate::type_reference("Int", &[]);
    let default_value = crate::int_literal(1);
    let node = factory
        .create(
            "Parameter",
            &[
                pattern.clone(),
                type_node.clone(),
                default_value.clone(),
                RuntimeValue::Int(0),
            ],
        )
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::Parameter);
    assert_runtime_eq!(crate::call_node(&node, "getPattern", &[]), pattern.clone());
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), type_node.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "getDefaultValue", &[]),
        default_value.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Int(0)
    );
    for property in ["isOptional", "isRest", "isReadonly"] {
        assert_runtime_eq!(
            crate::get_property(&node, property),
            RuntimeValue::Bool(false)
        );
    }
    assert_runtime_eq!(
        crate::get_property(&node, "annotations"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("public value: Int = 1".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&pattern, "setIdentifier", &[crate::identifier("changed")]).unwrap();
    crate::call_node(&type_node, "setTarget", &[crate::identifier("Changed")]).unwrap();
    crate::call_node(&default_value, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("public changed: Changed = 2".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("public value: Int = 1".into())
    );
}

#[test]
fn parameter_setters_modifiers_optional_clearing_and_invalid_usage() {
    let node = crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern("value", false),
            crate::type_reference("Int", &[]),
            crate::int_literal(1),
        ],
    );
    let next_pattern = crate::identifier_pattern("next", false);
    assert_runtime_eq!(
        crate::call_node(&node, "setPattern", std::slice::from_ref(&next_pattern)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getPattern", &[]), next_pattern);
    let next_type = crate::type_reference("String", &[]);
    crate::call_node(&node, "setType", std::slice::from_ref(&next_type)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getType", &[]), next_type);
    let next_default = crate::identifier("fallback");
    crate::call_node(
        &node,
        "setDefaultValue",
        std::slice::from_ref(&next_default),
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getDefaultValue", &[]),
        next_default
    );
    crate::call_node(&node, "setAccessModifier", &[RuntimeValue::Int(1)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Int(1)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("protected next: String = fallback".into())
    );

    crate::set_property(&node, "isReadonly", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("protected readonly next: String = fallback".into())
    );
    crate::set_property(&node, "isRest", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isOptional", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("protected readonly ...next?: String = fallback".into())
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isRest"),
        RuntimeValue::Bool(true)
    );
    crate::set_property(&node, "isRest", RuntimeValue::Bool(false)).unwrap();
    crate::set_property(&node, "isOptional", RuntimeValue::Bool(false)).unwrap();

    crate::call_node(&node, "setType", &[]).unwrap();
    crate::call_node(&node, "setDefaultValue", &[RuntimeValue::Undefined]).unwrap();
    crate::call_node(&node, "setAccessModifier", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getType", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getDefaultValue", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getAccessModifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("readonly next".into())
    );
    crate::set_property(&node, "isReadonly", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("next".into())
    );

    let minimal = crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern("only", false),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&minimal, "toString", &[]),
        RuntimeValue::String("only".into())
    );

    for result in [
        crate::make_result("Parameter", &[]),
        crate::make_result(
            "Parameter",
            &[
                crate::identifier_pattern("x", false),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("Parameter", &[crate::identifier("not-a-binding")]),
        crate::make_result(
            "Parameter",
            &[
                crate::identifier_pattern("x", false),
                crate::identifier("not-a-type"),
            ],
        ),
        crate::make_result(
            "Parameter",
            &[
                crate::identifier_pattern("x", false),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
        crate::make_result(
            "Parameter",
            &[
                crate::identifier_pattern("x", false),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Int(3),
            ],
        ),
    ] {
        crate::assert_invalid(result, "Parameter.create");
    }

    let invalid = crate::make_node("Parameter", &[crate::identifier_pattern("x", false)]);
    crate::assert_invalid(
        crate::call_node(&invalid, "setPattern", &[]),
        "Parameter.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(
            &invalid,
            "setPattern",
            &[crate::identifier("not-a-binding")],
        ),
        "Parameter.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(&invalid, "setType", &[crate::identifier("not-a-type")]),
        "Parameter.setType",
    );
    crate::assert_invalid(
        crate::call_node(
            &invalid,
            "setDefaultValue",
            &[crate::type_reference("Int", &[])],
        ),
        "Parameter.setDefaultValue",
    );
    crate::assert_invalid(
        crate::call_node(&invalid, "setAccessModifier", &[RuntimeValue::Int(3)]),
        "Parameter.setAccessModifier",
    );
    crate::assert_invalid(
        crate::call_node(&invalid, "getPattern", &[RuntimeValue::Undefined]),
        "Parameter.getPattern",
    );
    assert!(matches!(
        crate::set_property(&invalid, "isOptional", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&invalid, "annotations", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&invalid, "getAnnotations", &[]),
        "Parameter",
        "getAnnotations",
    );
}
