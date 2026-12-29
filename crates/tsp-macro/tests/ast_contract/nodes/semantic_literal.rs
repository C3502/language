//! Contract coverage for `Type.Literal`.

use crate::semantic_support as support;
use tsp_macro::RuntimeValue;

#[test]
fn all_literal_payload_kinds_are_preserved() {
    let views = support::parameter_types(
        "function target(i: 42, f: 1.5, s: \"hello\", b: true): Int { return i }",
    );
    assert_eq!(
        support::invoke(&views[0], "getValue", &[]).unwrap(),
        RuntimeValue::Int(42)
    );
    assert!(
        matches!(support::invoke(&views[1], "getValue", &[]).unwrap(), RuntimeValue::Float(v) if v == 1.5)
    );
    assert_eq!(
        support::invoke(&views[2], "getValue", &[]).unwrap(),
        RuntimeValue::String("hello".into())
    );
    assert_eq!(
        support::invoke(&views[3], "getValue", &[]).unwrap(),
        RuntimeValue::Bool(true)
    );
    for view in &views {
        assert_eq!(
            view.ast_node().unwrap().kind(),
            tsp_macro::macro_ast::AstNodeKind::TypeLiteral
        );
    }
}

#[test]
fn literal_base_methods_and_negative_calls_are_checked() {
    let views =
        support::parameter_types("function target(left: 42, right: 42): Int { return left }");
    support::assert_type_methods(&views[0]);
    assert_eq!(
        support::invoke(&views[0], "equals", std::slice::from_ref(&views[1])).unwrap(),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        support::text(&support::invoke(&views[0], "toString", &[]).unwrap()),
        "42"
    );
    support::assert_invalid(
        support::invoke(&views[0], "getValue", &[RuntimeValue::Int(1)]),
        "Type.Literal.getValue",
    );
    assert!(matches!(
        support::property(&views[0], "value"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
