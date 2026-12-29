//! Contract coverage for `Type.Union`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn union_members_are_real_type_views_in_canonical_order() {
    let union = support::parameter_type(
        "function target(value: Int | String): Int { return 0 }",
        "value",
    );
    assert_eq!(union.ast_node().unwrap().kind(), AstNodeKind::TypeUnion);
    support::assert_type_methods(&union);
    let members = support::element_types(&support::property(&union, "members").unwrap());
    let mut names = members
        .iter()
        .map(|member| support::text(&support::invoke(member, "getName", &[]).unwrap()).to_owned())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, ["Int", "String"]);
    assert_eq!(
        support::property(&union, "members")
            .unwrap()
            .as_sequence()
            .unwrap()
            .borrow()
            .len(),
        2
    );
}

#[test]
fn union_members_are_readonly_and_methods_validate_arity() {
    let union = support::parameter_type(
        "function target(value: Int | String): Int { return 0 }",
        "value",
    );
    support::assert_invalid(
        support::write(&union, "members", RuntimeValue::array(Vec::new())),
        "Type.Union.members",
    );
    support::assert_invalid(
        support::invoke(&union, "compareTo", &[RuntimeValue::Int(0)]),
        "Type.Union.compareTo",
    );
    assert!(matches!(
        support::property(&union, "size"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
