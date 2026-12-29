//! Contract coverage for `IndexedAccessType`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn indexed_access_getters_setters_clone_and_rendering() {
    let a = crate::type_reference("A", &[]);
    let b = crate::type_reference("B", &[]);
    let object = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![a.clone(), b.clone()])],
    );
    let index = crate::literal_type(RuntimeValue::String("key".into()));
    let indexed = crate::make_node("IndexedAccessType", &[object.clone(), index.clone()]);
    assert_eq!(
        indexed.ast_node().unwrap().kind(),
        AstNodeKind::IndexedAccessType
    );
    assert_runtime_eq!(
        crate::call_node(&indexed, "getObjectType", &[]),
        object.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&indexed, "getIndexType", &[]),
        index.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&indexed, "toString", &[]),
        RuntimeValue::String("(A | B)[\"key\"]".into())
    );

    let copy = crate::call_node(&indexed, "clone", &[]).unwrap();
    let original_object = crate::call_node(&indexed, "getObjectType", &[]).unwrap();
    let members = crate::get_property(&original_object, "types").unwrap();
    let first = members.as_sequence().unwrap().borrow()[0].clone();
    crate::call_node(&first, "setTarget", &[crate::identifier("Changed")]).unwrap();
    let original_index = crate::call_node(&indexed, "getIndexType", &[]).unwrap();
    crate::call_node(
        &original_index,
        "setValue",
        &[RuntimeValue::String("next".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&indexed, "toString", &[]),
        RuntimeValue::String("(Changed | B)[\"next\"]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("(A | B)[\"key\"]".into())
    );

    let replacement_object = crate::type_reference("Object", &[]);
    assert_runtime_eq!(
        crate::call_node(
            &indexed,
            "setObjectType",
            std::slice::from_ref(&replacement_object)
        ),
        indexed.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&indexed, "getObjectType", &[]),
        replacement_object
    );
    let replacement_index = crate::keyword_type(3);
    assert_runtime_eq!(
        crate::call_node(
            &indexed,
            "setIndexType",
            std::slice::from_ref(&replacement_index)
        ),
        indexed.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&indexed, "toString", &[]),
        RuntimeValue::String("Object[this]".into())
    );
}

#[test]
fn indexed_access_rejects_wrong_member_types_and_arity() {
    let ty = crate::type_reference("T", &[]);
    crate::assert_invalid(
        crate::make_result("IndexedAccessType", &[]),
        "IndexedAccessType.create",
    );
    crate::assert_invalid(
        crate::make_result("IndexedAccessType", std::slice::from_ref(&ty)),
        "IndexedAccessType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "IndexedAccessType",
            &[ty.clone(), crate::identifier("not-a-type")],
        ),
        "IndexedAccessType.create",
    );
    crate::assert_invalid(
        crate::make_result("IndexedAccessType", &[ty.clone(), ty.clone(), ty.clone()]),
        "IndexedAccessType.create",
    );
    let indexed = crate::make_node("IndexedAccessType", &[ty.clone(), ty]);
    crate::assert_invalid(
        crate::call_node(&indexed, "setObjectType", &[crate::identifier("x")]),
        "IndexedAccessType.setObjectType",
    );
    crate::assert_invalid(
        crate::call_node(&indexed, "setIndexType", &[]),
        "IndexedAccessType.setIndexType",
    );
    crate::assert_undeclared(
        crate::call_node(&indexed, "getObject", &[]),
        "IndexedAccessType",
        "getObject",
    );
}
