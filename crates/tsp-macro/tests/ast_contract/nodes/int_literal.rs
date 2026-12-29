//! Contract coverage for `IntLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let value = RuntimeValue::Int(9_007_199_254_740_993);
    let literal = factory
        .create("IntLiteral", std::slice::from_ref(&value))
        .unwrap();
    assert_eq!(literal.ast_node().unwrap().kind(), AstNodeKind::IntLiteral);
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(value.clone())
    );
    assert_eq!(
        crate::call_node(&literal, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );

    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    let updated = RuntimeValue::Int(-42);
    let fluent = crate::call_node(&literal, "setValue", std::slice::from_ref(&updated)).unwrap();
    assert_eq!(fluent, literal);
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(updated.clone())
    );
    assert_eq!(
        crate::call_node(&literal, "toString", &[]),
        Ok(RuntimeValue::String("-42".into()))
    );
    assert_eq!(crate::call_node(&copy, "getValue", &[]), Ok(value.clone()));
    assert_eq!(
        crate::call_node(&copy, "toString", &[]),
        Ok(RuntimeValue::String("9007199254740993".into()))
    );
}

#[test]
fn factory_and_setter_enforce_the_declared_value_type() {
    let mut factory = AstFactoryContext::default();
    for result in [
        factory.create("IntLiteral", &[]),
        factory.create("IntLiteral", &[RuntimeValue::String("1".into())]),
        factory.create("IntLiteral", &[RuntimeValue::Int(1), RuntimeValue::Int(2)]),
    ] {
        assert!(matches!(
            result,
            Err(AstError::InvalidAstOperation { operation, .. }) if operation == "IntLiteral.create"
        ));
    }
    let literal = factory
        .create("IntLiteral", &[RuntimeValue::Int(1)])
        .unwrap();
    assert!(matches!(
        crate::call_node(&literal, "setValue", &[RuntimeValue::Float(1.0)]),
        Err(AstError::InvalidAstOperation { operation, .. }) if operation == "IntLiteral.setValue"
    ));
    assert!(matches!(
        crate::call_node(&literal, "getValue", &[RuntimeValue::Undefined]),
        Err(AstError::InvalidAstOperation { operation, .. }) if operation == "IntLiteral.getValue"
    ));
}
