//! Contract coverage for `Type.Keyword`.

use crate::semantic_support as support;
use tsp_macro::RuntimeValue;

#[test]
fn keyword_name_and_inherited_type_methods_are_live() {
    let mut views =
        support::parameter_types("function target(left: Int, right: Int): Int { return left }");
    let keyword = views.remove(0);
    let other = views.remove(0);
    assert_eq!(
        support::text(&support::invoke(&keyword, "getName", &[]).unwrap()),
        "Int"
    );
    assert_eq!(
        support::text(&support::invoke(&keyword, "toString", &[]).unwrap()),
        "Int"
    );
    assert_eq!(
        support::invoke(&keyword, "equals", std::slice::from_ref(&other)).unwrap(),
        RuntimeValue::Bool(true)
    );
    let ordering = support::invoke(&keyword, "compareTo", std::slice::from_ref(&other)).unwrap();
    assert!(matches!(ordering, RuntimeValue::Enum { variant: 1, .. }));
}

#[test]
fn keyword_invalid_arguments_and_unknown_members_are_rejected() {
    let keyword =
        support::parameter_type("function target(value: unknown): Int { return 0 }", "value");
    assert_eq!(
        support::text(&support::invoke(&keyword, "getName", &[]).unwrap()),
        "unknown"
    );
    support::assert_invalid(
        support::invoke(&keyword, "getName", &[RuntimeValue::Int(1)]),
        "Type.Keyword.getName",
    );
    let method = support::property(&keyword, "getName").unwrap();
    assert!(matches!(method, RuntimeValue::BoundMethod { .. }));
    assert!(matches!(
        support::property(&keyword, "getMembers"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
