//! Contract coverage for `WildcardPattern`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn wildcard_pattern_creates_clones_and_renders() {
    let pattern = crate::make_node("WildcardPattern", &[]);
    assert_eq!(
        pattern.ast_node().unwrap().kind(),
        AstNodeKind::WildcardPattern
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("_".into())
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "getSourcePosition", &[]),
        RuntimeValue::Undefined
    );
    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
    assert_ne!(copy, pattern);
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("_".into())
    );
}

#[test]
fn wildcard_pattern_is_closed_and_rejects_factory_arguments() {
    for value in [
        RuntimeValue::Undefined,
        RuntimeValue::Null,
        RuntimeValue::String("_".into()),
    ] {
        crate::assert_invalid(
            crate::make_result("WildcardPattern", &[value]),
            "WildcardPattern.create",
        );
    }
    let pattern = crate::make_node("WildcardPattern", &[]);
    crate::assert_undeclared(
        crate::call_node(&pattern, "getValue", &[]),
        "WildcardPattern",
        "getValue",
    );
    crate::assert_undeclared(
        crate::get_property(&pattern, "value"),
        "WildcardPattern",
        "value",
    );
    assert!(matches!(
        crate::set_property(&pattern, "value", RuntimeValue::Undefined),
        Err(AstError::UndeclaredMember { .. })
    ));
}
