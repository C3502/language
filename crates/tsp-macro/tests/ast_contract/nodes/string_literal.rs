//! Contract coverage for `StringLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_escaped_text() {
    let mut factory = AstFactoryContext::default();
    let value = RuntimeValue::String("line \"quoted\" \\ \n\t\0😀\u{2028}".into());
    let literal = factory
        .create("StringLiteral", std::slice::from_ref(&value))
        .unwrap();
    assert_eq!(
        literal.ast_node().unwrap().kind(),
        AstNodeKind::StringLiteral
    );
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(value.clone())
    );
    assert_eq!(
        crate::call_node(&literal, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );

    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    let updated = RuntimeValue::String("updated".into());
    let fluent = crate::call_node(&literal, "setValue", std::slice::from_ref(&updated)).unwrap();
    assert_eq!(fluent, literal);
    assert_eq!(crate::call_node(&literal, "getValue", &[]), Ok(updated));
    assert_eq!(crate::call_node(&copy, "getValue", &[]), Ok(value.clone()));
    assert_eq!(
        crate::call_node(&copy, "toString", &[]),
        Ok(RuntimeValue::String(
            r#""line \"quoted\" \\ \n\t\0😀\u{2028}""#.into()
        ))
    );
}

#[test]
fn factory_and_setter_enforce_the_declared_value_type() {
    let mut factory = AstFactoryContext::default();
    for result in [
        factory.create("StringLiteral", &[]),
        factory.create("StringLiteral", &[RuntimeValue::Int(1)]),
        factory.create(
            "StringLiteral",
            &[
                RuntimeValue::String("a".into()),
                RuntimeValue::String("b".into()),
            ],
        ),
    ] {
        assert!(matches!(
            result,
            Err(AstError::InvalidAstOperation { operation, .. })
                if operation == "StringLiteral.create"
        ));
    }
    let literal = factory
        .create("StringLiteral", &[RuntimeValue::String("old".into())])
        .unwrap();
    assert!(matches!(
        crate::call_node(&literal, "setValue", &[RuntimeValue::Bool(true)]),
        Err(AstError::InvalidAstOperation { operation, .. })
            if operation == "StringLiteral.setValue"
    ));
}
