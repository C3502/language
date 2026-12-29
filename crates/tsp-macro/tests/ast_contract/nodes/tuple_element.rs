//! Contract coverage for `TupleElement`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn tuple_element_members_render_defaults_and_deep_clone() {
    let ty = crate::type_reference("Int", &[]);
    let element = crate::make_node(
        "TupleElement",
        &[
            ty.clone(),
            RuntimeValue::Bool(false),
            RuntimeValue::Bool(false),
        ],
    );
    assert_eq!(
        element.ast_node().unwrap().kind(),
        AstNodeKind::TupleElement
    );
    assert_runtime_eq!(
        crate::call_node(&element, "getIdentifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(crate::call_node(&element, "getType", &[]), ty.clone());
    assert_runtime_eq!(
        crate::get_property(&element, "isOptional"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::get_property(&element, "isRest"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("Int".into())
    );

    let label = crate::identifier("count");
    assert_runtime_eq!(
        crate::call_node(&element, "setIdentifier", std::slice::from_ref(&label)),
        element.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&element, "getIdentifier", &[]),
        label.clone()
    );
    crate::set_property(&element, "isOptional", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("count?: Int".into())
    );
    let copy = crate::call_node(&element, "clone", &[]).unwrap();

    let original_label = crate::call_node(&element, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_label,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("changed?: Int".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("count?: Int".into())
    );
    let original_type = crate::call_node(&element, "getType", &[]).unwrap();
    crate::call_node(&original_type, "setTarget", &[crate::identifier("String")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("changed?: String".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("count?: Int".into())
    );

    crate::set_property(&element, "isRest", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("...changed?: String".into())
    );
    let replacement = crate::type_reference("Next", &[]);
    assert_runtime_eq!(
        crate::call_node(&element, "setType", std::slice::from_ref(&replacement)),
        element.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("...changed?: Next".into())
    );
    crate::call_node(&element, "setIdentifier", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&element, "getIdentifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&element, "toString", &[]),
        RuntimeValue::String("...Next?".into())
    );
}

#[test]
fn tuple_element_validates_factory_setters_and_properties() {
    let ty = crate::type_reference("Int", &[]);
    let element = crate::make_node("TupleElement", std::slice::from_ref(&ty));
    crate::assert_invalid(
        crate::make_result("TupleElement", &[]),
        "TupleElement.create",
    );
    crate::assert_invalid(
        crate::make_result("TupleElement", &[crate::identifier("not-a-type")]),
        "TupleElement.create",
    );
    crate::assert_invalid(
        crate::make_result("TupleElement", &[ty.clone(), RuntimeValue::Int(1)]),
        "TupleElement.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TupleElement",
            &[ty.clone(), RuntimeValue::Bool(false), RuntimeValue::Int(1)],
        ),
        "TupleElement.create",
    );
    crate::assert_invalid(
        crate::call_node(&element, "setType", &[crate::identifier("not-a-type")]),
        "TupleElement.setType",
    );
    crate::assert_invalid(
        crate::call_node(&element, "setIdentifier", std::slice::from_ref(&ty)),
        "TupleElement.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&element, "getType", &[ty]),
        "TupleElement.getType",
    );
    assert!(matches!(
        crate::set_property(&element, "isOptional", RuntimeValue::String("yes".into())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&element, "getTypeNode", &[]),
        "TupleElement",
        "getTypeNode",
    );
    crate::assert_undeclared(
        crate::get_property(&element, "type"),
        "TupleElement",
        "type",
    );
}
