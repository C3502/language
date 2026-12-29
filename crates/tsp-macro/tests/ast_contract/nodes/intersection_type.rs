//! Contract coverage for `IntersectionType`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn intersection_type_members_render_clone_and_detach() {
    let first = crate::type_reference("A", &[]);
    let second = crate::type_reference("B", &[]);
    let intersection = crate::make_node(
        "IntersectionType",
        &[RuntimeValue::array(vec![first.clone(), second.clone()])],
    );
    assert_eq!(
        intersection.ast_node().unwrap().kind(),
        AstNodeKind::IntersectionType
    );
    assert_runtime_eq!(
        crate::get_property(&intersection, "types"),
        RuntimeValue::array(vec![first.clone(), second.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&intersection, "toString", &[]),
        RuntimeValue::String("A & B".into())
    );
    let copy = crate::call_node(&intersection, "clone", &[]).unwrap();
    let members = crate::get_property(&intersection, "types").unwrap();
    let original_second = members.as_sequence().unwrap().borrow()[1].clone();
    crate::call_node(
        &original_second,
        "setTarget",
        &[crate::identifier("Changed")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&intersection, "toString", &[]),
        RuntimeValue::String("A & Changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("A & B".into())
    );
}

#[test]
fn intersection_type_parenthesizes_unions_and_rejects_bad_inputs() {
    let a = crate::type_reference("A", &[]);
    let b = crate::type_reference("B", &[]);
    let c = crate::type_reference("C", &[]);
    let union = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![a.clone(), b.clone()])],
    );
    let intersection = crate::make_node(
        "IntersectionType",
        &[RuntimeValue::array(vec![union, c.clone()])],
    );
    assert_runtime_eq!(
        crate::call_node(&intersection, "toString", &[]),
        RuntimeValue::String("(A | B) & C".into())
    );
    assert_runtime_eq!(
        crate::call_node(&crate::make_node("IntersectionType", &[]), "toString", &[]),
        RuntimeValue::String(String::new())
    );
    assert!(matches!(
        crate::set_property(&intersection, "types", RuntimeValue::array(Vec::new())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_invalid(
        crate::make_result(
            "IntersectionType",
            &[RuntimeValue::array(vec![
                crate::identifier("not-a-type"),
                c,
            ])],
        ),
        "IntersectionType.create",
    );
    crate::assert_invalid(
        crate::make_result("IntersectionType", &[RuntimeValue::Bool(true)]),
        "IntersectionType.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "IntersectionType",
            &[
                RuntimeValue::array(Vec::new()),
                RuntimeValue::array(Vec::new()),
            ],
        ),
        "IntersectionType.create",
    );
    crate::assert_undeclared(
        crate::call_node(&intersection, "getTypes", &[]),
        "IntersectionType",
        "getTypes",
    );
}
