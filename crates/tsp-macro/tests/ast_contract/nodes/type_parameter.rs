//! Contract coverage for `TypeParameter`.

use tsp_macro::macro_ast::{AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn type_parameter_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let identifier = crate::identifier("T");
    let constraint = crate::type_reference("Base", &[]);
    let default_type = crate::type_reference("Fallback", &[]);
    let node = factory
        .create(
            "TypeParameter",
            &[identifier.clone(), constraint.clone(), default_type.clone()],
        )
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::TypeParameter);
    assert_runtime_eq!(crate::call_node(&node, "getIdentifier", &[]), identifier);
    assert_runtime_eq!(crate::call_node(&node, "getConstraint", &[]), constraint);
    assert_runtime_eq!(crate::call_node(&node, "getDefault", &[]), default_type);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("T extends Base = Fallback".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_identifier = crate::call_node(&node, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_identifier,
        "setName",
        &[RuntimeValue::String("U".into())],
    )
    .unwrap();
    let original_constraint = crate::call_node(&node, "getConstraint", &[]).unwrap();
    crate::call_node(
        &original_constraint,
        "setTarget",
        &[crate::identifier("ChangedBase")],
    )
    .unwrap();
    let original_default = crate::call_node(&node, "getDefault", &[]).unwrap();
    crate::call_node(
        &original_default,
        "setTarget",
        &[crate::identifier("ChangedFallback")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("U extends ChangedBase = ChangedFallback".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("T extends Base = Fallback".into())
    );
}

#[test]
fn type_parameter_setters_optional_clearing_and_invalid_usage() {
    let node = crate::make_node(
        "TypeParameter",
        &[
            crate::identifier("T"),
            crate::type_reference("Base", &[]),
            crate::type_reference("Default", &[]),
        ],
    );

    let next_identifier = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(
            &node,
            "setIdentifier",
            std::slice::from_ref(&next_identifier)
        ),
        node.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        next_identifier
    );

    let next_constraint = crate::type_reference("Constraint", &[]);
    assert_runtime_eq!(
        crate::call_node(
            &node,
            "setConstraint",
            std::slice::from_ref(&next_constraint)
        ),
        node.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getConstraint", &[]),
        next_constraint
    );
    crate::call_node(&node, "setConstraint", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getConstraint", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Next = Default".into())
    );

    let next_default = crate::type_reference("NextDefault", &[]);
    crate::call_node(&node, "setDefault", std::slice::from_ref(&next_default)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getDefault", &[]), next_default);
    crate::call_node(&node, "setDefault", &[RuntimeValue::Undefined]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getDefault", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Next".into())
    );

    let bare = crate::make_node(
        "TypeParameter",
        &[
            crate::identifier("T"),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("T".into())
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getConstraint", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getDefault", &[]),
        RuntimeValue::Undefined
    );

    for result in [
        crate::make_result("TypeParameter", &[]),
        crate::make_result(
            "TypeParameter",
            &[
                crate::identifier("T"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Int(1),
            ],
        ),
        crate::make_result(
            "TypeParameter",
            &[
                crate::identifier("T"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Bool(false),
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result("TypeParameter", &[RuntimeValue::String("T".into())]),
        crate::make_result(
            "TypeParameter",
            &[crate::identifier("T"), crate::identifier("not-a-type")],
        ),
        crate::make_result(
            "TypeParameter",
            &[
                crate::identifier("T"),
                RuntimeValue::Undefined,
                crate::identifier("not-a-type"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "TypeParameter.create");
    }

    crate::assert_invalid(
        crate::call_node(&bare, "setIdentifier", &[]),
        "TypeParameter.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(
            &bare,
            "setIdentifier",
            &[crate::identifier("A"), crate::identifier("B")],
        ),
        "TypeParameter.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(
            &bare,
            "setIdentifier",
            &[crate::identifier_pattern("x", false)],
        ),
        "TypeParameter.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setConstraint", &[crate::identifier("not-a-type")]),
        "TypeParameter.setConstraint",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "setDefault", &[crate::identifier("not-a-type")]),
        "TypeParameter.setDefault",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getIdentifier", &[RuntimeValue::Undefined]),
        "TypeParameter.getIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getConstraint", &[RuntimeValue::Undefined]),
        "TypeParameter.getConstraint",
    );
    crate::assert_invalid(
        crate::call_node(&bare, "getDefault", &[RuntimeValue::Undefined]),
        "TypeParameter.getDefault",
    );
    crate::assert_undeclared(
        crate::call_node(&bare, "getType", &[]),
        "TypeParameter",
        "getType",
    );
}
