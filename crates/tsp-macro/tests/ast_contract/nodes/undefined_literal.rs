//! Contract coverage for `UndefinedLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let literal = factory.create("UndefinedLiteral", &[]).unwrap();
    assert_eq!(
        literal.ast_node().unwrap().kind(),
        AstNodeKind::UndefinedLiteral
    );
    assert_eq!(
        crate::call_node(&literal, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );
    assert_eq!(
        crate::call_node(&literal, "toString", &[]),
        Ok(RuntimeValue::String("undefined".into()))
    );
    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    assert_ne!(copy, literal);
    assert_eq!(
        crate::call_node(&copy, "toString", &[]),
        Ok(RuntimeValue::String("undefined".into()))
    );
    assert!(matches!(
        crate::call_node(&literal, "getValue", &[]),
        Err(AstError::UndeclaredMember { kind, member })
            if kind == "UndefinedLiteral" && member == "getValue"
    ));
}

#[test]
fn factory_rejects_arguments() {
    let mut factory = AstFactoryContext::default();
    assert!(matches!(
        factory.create("UndefinedLiteral", &[RuntimeValue::Undefined]),
        Err(AstError::InvalidAstOperation { operation, .. })
            if operation == "UndefinedLiteral.create"
    ));
}
