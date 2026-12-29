//! Contract coverage for `ArrayType`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn array_type_getters_setters_properties_clone_and_rendering() {
    let element = crate::type_reference("Box", &[]);
    let array = crate::make_node("ArrayType", &[element.clone(), RuntimeValue::Bool(false)]);
    assert_eq!(array.ast_node().unwrap().kind(), AstNodeKind::ArrayType);
    assert_runtime_eq!(
        crate::call_node(&array, "getElementType", &[]),
        element.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&array, "isReadonly"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&array, "toString", &[]),
        RuntimeValue::String("Box[]".into())
    );

    let copy = crate::call_node(&array, "clone", &[]).unwrap();
    let original_element = crate::call_node(&array, "getElementType", &[]).unwrap();
    crate::call_node(
        &original_element,
        "setTarget",
        &[crate::identifier("Changed")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&array, "toString", &[]),
        RuntimeValue::String("Changed[]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("Box[]".into())
    );

    crate::set_property(&array, "isReadonly", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(
        crate::get_property(&array, "isReadonly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&array, "toString", &[]),
        RuntimeValue::String("readonly Changed[]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("Box[]".into())
    );

    let replacement = crate::type_reference("Next", &[]);
    assert_runtime_eq!(
        crate::call_node(&array, "setElementType", std::slice::from_ref(&replacement)),
        array.clone()
    );
    assert_runtime_eq!(crate::call_node(&array, "getElementType", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&array, "toString", &[]),
        RuntimeValue::String("readonly Next[]".into())
    );
}

#[test]
fn array_type_handles_precedence_defaults_and_invalid_inputs() {
    let a = crate::type_reference("A", &[]);
    let b = crate::type_reference("B", &[]);
    let union = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![a.clone(), b.clone()])],
    );
    let array = crate::make_node("ArrayType", std::slice::from_ref(&union));
    assert_runtime_eq!(
        crate::call_node(&array, "toString", &[]),
        RuntimeValue::String("(A | B)[]".into())
    );
    crate::assert_invalid(crate::make_result("ArrayType", &[]), "ArrayType.create");
    crate::assert_invalid(
        crate::make_result("ArrayType", &[crate::identifier("not-a-type")]),
        "ArrayType.create",
    );
    crate::assert_invalid(
        crate::make_result("ArrayType", &[a.clone(), RuntimeValue::Int(1)]),
        "ArrayType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "ArrayType",
            &[
                a.clone(),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(false),
            ],
        ),
        "ArrayType.create",
    );
    crate::assert_invalid(
        crate::call_node(&array, "setElementType", &[crate::identifier("not-a-type")]),
        "ArrayType.setElementType",
    );
    assert!(matches!(
        crate::set_property(&array, "isReadonly", RuntimeValue::Int(1)),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::call_node(&array, "setElementType", &[]),
        "ArrayType.setElementType",
    );
    crate::assert_undeclared(
        crate::call_node(&array, "getIsReadonly", &[]),
        "ArrayType",
        "getIsReadonly",
    );
    crate::assert_undeclared(
        crate::call_node(&array, "setIsReadonly", &[]),
        "ArrayType",
        "setIsReadonly",
    );
}
