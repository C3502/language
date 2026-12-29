//! Contract coverage for `BooleanLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let literal = factory
        .create("BooleanLiteral", &[RuntimeValue::Bool(true)])
        .unwrap();
    assert_eq!(
        literal.ast_node().unwrap().kind(),
        AstNodeKind::BooleanLiteral
    );
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(RuntimeValue::Bool(true))
    );
    assert_eq!(
        crate::call_node(&literal, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );

    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    let fluent = crate::call_node(&literal, "setValue", &[RuntimeValue::Bool(false)]).unwrap();
    assert_eq!(fluent, literal);
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(RuntimeValue::Bool(false))
    );
    assert_eq!(
        crate::call_node(&literal, "toString", &[]),
        Ok(RuntimeValue::String("false".into()))
    );
    assert_eq!(
        crate::call_node(&copy, "toString", &[]),
        Ok(RuntimeValue::String("true".into()))
    );
}

#[test]
fn factory_and_setter_enforce_the_declared_value_type() {
    let mut factory = AstFactoryContext::default();
    for result in [
        factory.create("BooleanLiteral", &[]),
        factory.create("BooleanLiteral", &[RuntimeValue::Int(1)]),
        factory.create(
            "BooleanLiteral",
            &[RuntimeValue::Bool(true), RuntimeValue::Bool(false)],
        ),
    ] {
        assert!(matches!(
            result,
            Err(AstError::InvalidAstOperation { operation, .. })
                if operation == "BooleanLiteral.create"
        ));
    }
    let literal = factory
        .create("BooleanLiteral", &[RuntimeValue::Bool(true)])
        .unwrap();
    assert!(matches!(
        crate::call_node(&literal, "setValue", &[RuntimeValue::String("true".into())]),
        Err(AstError::InvalidAstOperation { operation, .. })
            if operation == "BooleanLiteral.setValue"
    ));
}
