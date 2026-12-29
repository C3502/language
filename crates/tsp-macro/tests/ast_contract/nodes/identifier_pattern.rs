//! Contract coverage for `IdentifierPattern`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn identifier_pattern_members_render_and_clone_detach_children() {
    let name = crate::identifier("value");
    let pattern = crate::make_node("IdentifierPattern", std::slice::from_ref(&name));
    assert_eq!(
        pattern.ast_node().unwrap().kind(),
        AstNodeKind::IdentifierPattern
    );
    assert_runtime_eq!(crate::call_node(&pattern, "getIdentifier", &[]), name);
    assert_runtime_eq!(
        crate::get_property(&pattern, "isMutable"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("value".into())
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "getSourcePosition", &[]),
        RuntimeValue::Undefined
    );

    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
    let original_name = crate::call_node(&pattern, "getIdentifier", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(
            &original_name,
            "setName",
            &[RuntimeValue::String("changed".into())]
        ),
        original_name.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value".into())
    );

    assert_eq!(
        crate::set_property(&pattern, "isMutable", RuntimeValue::Bool(true)),
        Ok(())
    );
    assert_runtime_eq!(
        crate::get_property(&pattern, "isMutable"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("let changed".into())
    );

    let replacement = crate::identifier("next");
    assert_runtime_eq!(
        crate::call_node(
            &pattern,
            "setIdentifier",
            std::slice::from_ref(&replacement)
        ),
        pattern.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "getIdentifier", &[]),
        replacement
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("let next".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value".into())
    );
}

#[test]
fn identifier_pattern_validates_arguments_properties_and_members() {
    let name = crate::identifier("item");
    let defaulted = crate::make_node(
        "IdentifierPattern",
        &[name.clone(), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::get_property(&defaulted, "isMutable"),
        RuntimeValue::Bool(false)
    );

    for result in [
        crate::make_result("IdentifierPattern", &[]),
        crate::make_result("IdentifierPattern", &[RuntimeValue::String("item".into())]),
        crate::make_result(
            "IdentifierPattern",
            &[name.clone(), RuntimeValue::String("true".into())],
        ),
        crate::make_result(
            "IdentifierPattern",
            &[
                name.clone(),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(true),
            ],
        ),
    ] {
        crate::assert_invalid(result, "IdentifierPattern.create");
    }

    let pattern = crate::make_node("IdentifierPattern", std::slice::from_ref(&name));
    crate::assert_invalid(
        crate::call_node(&pattern, "setIdentifier", &[]),
        "IdentifierPattern.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setIdentifier",
            &[RuntimeValue::String("replacement".into())],
        ),
        "IdentifierPattern.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setIdentifier", &[name.clone(), name.clone()]),
        "IdentifierPattern.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "getIdentifier", std::slice::from_ref(&name)),
        "IdentifierPattern.getIdentifier",
    );
    crate::assert_invalid(
        crate::set_property(&pattern, "isMutable", RuntimeValue::Undefined),
        "IdentifierPattern.isMutable",
    );
    crate::assert_undeclared(
        crate::call_node(&pattern, "getMutable", &[]),
        "IdentifierPattern",
        "getMutable",
    );
    crate::assert_undeclared(
        crate::get_property(&pattern, "identifier"),
        "IdentifierPattern",
        "identifier",
    );
    assert!(matches!(
        crate::set_property(&pattern, "identifier", name),
        Err(AstError::UndeclaredMember { .. })
    ));
}
