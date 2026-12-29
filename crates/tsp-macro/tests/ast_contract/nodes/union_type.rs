//! Contract coverage for `UnionType`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn union_type_members_render_clone_and_detach() {
    let first = crate::type_reference("A", &[]);
    let second = crate::type_reference("B", &[]);
    let union = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![first.clone(), second.clone()])],
    );
    assert_eq!(union.ast_node().unwrap().kind(), AstNodeKind::UnionType);
    assert_runtime_eq!(
        crate::get_property(&union, "types"),
        RuntimeValue::array(vec![first.clone(), second.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&union, "toString", &[]),
        RuntimeValue::String("A | B".into())
    );
    let empty = crate::make_node("UnionType", &[]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String(String::new())
    );

    let copy = crate::call_node(&union, "clone", &[]).unwrap();
    let members = crate::get_property(&union, "types").unwrap();
    let original_first = members.as_sequence().unwrap().borrow()[0].clone();
    crate::call_node(
        &original_first,
        "setTarget",
        &[crate::identifier("Changed")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&union, "toString", &[]),
        RuntimeValue::String("Changed | B".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("A | B".into())
    );
}

#[test]
fn union_type_nesting_precedence_and_invalid_inputs() {
    let a = crate::type_reference("A", &[]);
    let b = crate::type_reference("B", &[]);
    let c = crate::type_reference("C", &[]);
    let intersection = crate::make_node(
        "IntersectionType",
        &[RuntimeValue::array(vec![a.clone(), b.clone()])],
    );
    let union = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![intersection, c.clone()])],
    );
    assert_runtime_eq!(
        crate::call_node(&union, "toString", &[]),
        RuntimeValue::String("A & B | C".into())
    );
    assert!(matches!(
        crate::set_property(&union, "types", RuntimeValue::array(Vec::new())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::make_result(
            "UnionType",
            &[RuntimeValue::array(vec![crate::identifier("x")])],
        ),
        "UnionType.create",
    );
    crate::assert_invalid(
        crate::make_result("UnionType", &[crate::identifier("x")]),
        "UnionType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "UnionType",
            &[
                RuntimeValue::array(Vec::new()),
                RuntimeValue::array(Vec::new()),
            ],
        ),
        "UnionType.create",
    );
    crate::assert_undeclared(
        crate::call_node(&union, "getTypes", &[]),
        "UnionType",
        "getTypes",
    );
    crate::assert_undeclared(
        crate::call_node(&union, "setTypes", &[]),
        "UnionType",
        "setTypes",
    );
}
