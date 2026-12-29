//! Contract coverage for `TupleType`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn tuple_type_elements_readonly_render_and_clone_detachment() {
    let int = crate::type_reference("Int", &[]);
    let text = crate::type_reference("String", &[]);
    let first = crate::make_node("TupleElement", std::slice::from_ref(&int));
    let second = crate::make_node(
        "TupleElement",
        &[
            text.clone(),
            RuntimeValue::Bool(true),
            RuntimeValue::Bool(false),
        ],
    );
    crate::call_node(&second, "setIdentifier", &[crate::identifier("name")]).unwrap();
    let rest_type = crate::make_node(
        "ArrayType",
        &[crate::type_reference("Int", &[]), RuntimeValue::Bool(false)],
    );
    let third = crate::make_node(
        "TupleElement",
        &[
            rest_type,
            RuntimeValue::Bool(false),
            RuntimeValue::Bool(true),
        ],
    );
    let tuple = crate::make_node(
        "TupleType",
        &[
            RuntimeValue::array(vec![first.clone(), second.clone(), third.clone()]),
            RuntimeValue::Bool(true),
        ],
    );
    assert_eq!(tuple.ast_node().unwrap().kind(), AstNodeKind::TupleType);
    assert_runtime_eq!(
        crate::get_property(&tuple, "elements"),
        RuntimeValue::array(vec![first.clone(), second.clone(), third.clone()])
    );
    assert_runtime_eq!(
        crate::get_property(&tuple, "isReadonly"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&tuple, "toString", &[]),
        RuntimeValue::String("readonly [Int, name?: String, ...Int[]]".into())
    );

    let copy = crate::call_node(&tuple, "clone", &[]).unwrap();
    let elements = crate::get_property(&tuple, "elements").unwrap();
    let original_second = elements.as_sequence().unwrap().borrow()[1].clone();
    crate::set_property(&original_second, "isOptional", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&tuple, "toString", &[]),
        RuntimeValue::String("readonly [Int, name: String, ...Int[]]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("readonly [Int, name?: String, ...Int[]]".into())
    );
    crate::set_property(&tuple, "isReadonly", RuntimeValue::Bool(false)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&tuple, "toString", &[]),
        RuntimeValue::String("[Int, name: String, ...Int[]]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("readonly [Int, name?: String, ...Int[]]".into())
    );
}

#[test]
fn tuple_type_rejects_bad_elements_and_readonly_property_writes() {
    let element = crate::make_node(
        "TupleElement",
        &[
            crate::type_reference("Int", &[]),
            RuntimeValue::Bool(false),
            RuntimeValue::Bool(false),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&crate::make_node("TupleType", &[]), "toString", &[]),
        RuntimeValue::String("[]".into())
    );
    crate::assert_invalid(
        crate::make_result(
            "TupleType",
            &[RuntimeValue::array(vec![crate::type_reference("Int", &[])])],
        ),
        "TupleType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TupleType",
            &[
                RuntimeValue::array(vec![element.clone()]),
                RuntimeValue::Int(1),
            ],
        ),
        "TupleType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TupleType",
            &[
                RuntimeValue::array(vec![element]),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(false),
            ],
        ),
        "TupleType.create",
    );
    let tuple = crate::make_node("TupleType", &[RuntimeValue::array(Vec::new())]);
    assert!(matches!(
        crate::set_property(&tuple, "elements", RuntimeValue::array(Vec::new())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    assert!(matches!(
        crate::set_property(&tuple, "isReadonly", RuntimeValue::String("true".into())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&tuple, "getElements", &[]),
        "TupleType",
        "getElements",
    );
    crate::assert_undeclared(
        crate::call_node(&tuple, "setElements", &[]),
        "TupleType",
        "setElements",
    );
}
