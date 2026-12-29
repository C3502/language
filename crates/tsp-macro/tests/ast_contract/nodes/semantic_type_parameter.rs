//! Contract coverage for `Type.TypeParameter`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
function bounded<T extends Int>(value: T): T { return value }
function free<U>(other: U): U { return other }
"#;

#[test]
fn type_parameter_name_and_constraint_are_real_views() {
    let bounded = support::parameter_type(SOURCE, "value");
    assert_eq!(
        bounded.ast_node().unwrap().kind(),
        AstNodeKind::TypeTypeParameter
    );
    support::assert_type_methods(&bounded);
    assert_eq!(
        support::text(&support::invoke(&bounded, "getName", &[]).unwrap()),
        "T"
    );
    let constraint = support::invoke(&bounded, "getConstraint", &[]).unwrap();
    assert_eq!(
        constraint.ast_node().unwrap().kind(),
        AstNodeKind::TypeKeyword
    );
    assert_eq!(
        support::text(&support::invoke(&constraint, "getName", &[]).unwrap()),
        "Int"
    );
    let free = support::parameter_type(SOURCE, "other");
    assert_eq!(
        support::invoke(&free, "getConstraint", &[]).unwrap(),
        RuntimeValue::Undefined
    );
}

#[test]
fn type_parameter_invalid_arguments_and_unknown_members_trap() {
    let bounded = support::parameter_type(SOURCE, "value");
    support::assert_invalid(
        support::invoke(&bounded, "getName", &[RuntimeValue::Int(0)]),
        "Type.TypeParameter.getName",
    );
    support::assert_invalid(
        support::invoke(&bounded, "getConstraint", &[RuntimeValue::Int(0)]),
        "Type.TypeParameter.getConstraint",
    );
    assert!(matches!(
        support::property(&bounded, "name"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
