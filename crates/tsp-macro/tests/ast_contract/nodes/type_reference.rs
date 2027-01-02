//! Contract coverage for `TypeReference`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn type_reference_reads_mutates_clones_and_renders_nested_arguments() {
    let namespace = crate::make_node(
        "QualifiedName",
        &[crate::identifier("pkg"), crate::identifier("types")],
    );
    let target = crate::make_node("QualifiedName", &[namespace, crate::identifier("Array")]);
    let element = crate::type_reference("Element", &[]);
    let length = crate::keyword_type(0);
    let reference = crate::make_node(
        "TypeReference",
        &[
            target.clone(),
            RuntimeValue::array(vec![element.clone(), length.clone()]),
        ],
    );
    assert_eq!(
        reference.ast_node().unwrap().kind(),
        AstNodeKind::TypeReference
    );
    assert_runtime_eq!(crate::call_node(&reference, "getTarget", &[]), target);
    assert_runtime_eq!(
        crate::get_property(&reference, "typeArguments"),
        RuntimeValue::array(vec![element.clone(), length.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&reference, "toString", &[]),
        RuntimeValue::String("pkg.types.Array<Element, unknown>".into())
    );

    let copy = crate::call_node(&reference, "clone", &[]).unwrap();
    let arguments = crate::get_property(&reference, "typeArguments").unwrap();
    let original_element = arguments.as_sequence().unwrap().borrow()[0].clone();
    assert_runtime_eq!(
        crate::call_node(
            &original_element,
            "setTarget",
            &[crate::identifier("Changed")]
        ),
        original_element.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&reference, "toString", &[]),
        RuntimeValue::String("pkg.types.Array<Changed, unknown>".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("pkg.types.Array<Element, unknown>".into())
    );
    let original_target = crate::call_node(&reference, "getTarget", &[]).unwrap();
    crate::call_node(&original_target, "setRight", &[crate::identifier("Box")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&reference, "toString", &[]),
        RuntimeValue::String("pkg.types.Box<Changed, unknown>".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("pkg.types.Array<Element, unknown>".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&reference, "setTarget", std::slice::from_ref(&replacement)),
        reference.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&reference, "getTarget", &[]),
        replacement.clone()
    );
    let bare = crate::make_node("TypeReference", std::slice::from_ref(&replacement));
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("Next".into())
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "typeArguments"),
        RuntimeValue::array(Vec::new())
    );
}

#[test]
fn type_reference_rejects_wrong_types_arity_and_readonly_writes() {
    let id = crate::identifier("Box");
    let ty = crate::keyword_type(0);
    crate::assert_invalid(
        crate::make_result("TypeReference", &[]),
        "TypeReference.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeReference",
            &[id.clone(), RuntimeValue::array(vec![id.clone()])],
        ),
        "TypeReference.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeReference",
            &[
                crate::literal_type(RuntimeValue::Int(1)),
                RuntimeValue::array(vec![ty.clone()]),
            ],
        ),
        "TypeReference.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeReference",
            &[
                id.clone(),
                RuntimeValue::array(vec![ty.clone()]),
                ty.clone(),
            ],
        ),
        "TypeReference.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeReference",
            &[
                id.clone(),
                RuntimeValue::array(vec![ty.clone()]),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
            ],
        ),
        "TypeReference.create",
    );
    let reference = crate::make_node(
        "TypeReference",
        &[id.clone(), RuntimeValue::array(vec![ty.clone()])],
    );
    crate::assert_invalid(
        crate::call_node(&reference, "setTarget", std::slice::from_ref(&ty)),
        "TypeReference.setTarget",
    );
    crate::assert_invalid(
        crate::call_node(&reference, "getTarget", std::slice::from_ref(&ty)),
        "TypeReference.getTarget",
    );
    assert!(matches!(
        crate::set_property(&reference, "typeArguments", RuntimeValue::array(Vec::new())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&reference, "getTypeArguments", &[]),
        "TypeReference",
        "getTypeArguments",
    );
    crate::assert_undeclared(
        crate::call_node(&reference, "setTypeArguments", &[]),
        "TypeReference",
        "setTypeArguments",
    );
}
