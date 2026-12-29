//! Contract coverage for `Type.Intersection`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn intersection_members_are_real_type_views_in_canonical_order() {
    let intersection = support::parameter_type("interface A { a: Int } interface B { b: String } function target(value: A & B): Int { return 0 }", "value");
    assert_eq!(
        intersection.ast_node().unwrap().kind(),
        AstNodeKind::TypeIntersection
    );
    support::assert_type_methods(&intersection);
    let members = support::element_types(&support::property(&intersection, "members").unwrap());
    assert_eq!(members.len(), 2);
    assert!(members
        .iter()
        .all(|member| member.ast_node().unwrap().kind() == AstNodeKind::TypeInterface));
    assert!(support::text(&support::invoke(&intersection, "toString", &[]).unwrap()).contains('&'));
}

#[test]
fn intersection_members_and_base_methods_reject_bad_use() {
    let intersection = support::parameter_type("interface A { a: Int } interface B { b: String } function target(value: A & B): Int { return 0 }", "value");
    support::assert_invalid(
        support::write(&intersection, "members", RuntimeValue::array(Vec::new())),
        "Type.Intersection.members",
    );
    support::assert_invalid(
        support::invoke(&intersection, "equals", &[RuntimeValue::Int(0)]),
        "Type.Intersection.equals",
    );
}
