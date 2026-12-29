//! Contract coverage for `FloatLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_float_typed_spelling() {
    let mut factory = AstFactoryContext::default();
    let literal = factory
        .create("FloatLiteral", &[RuntimeValue::Float(1.5)])
        .unwrap();
    assert_eq!(
        literal.ast_node().unwrap().kind(),
        AstNodeKind::FloatLiteral
    );
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(RuntimeValue::Float(1.5))
    );
    assert_eq!(
        crate::call_node(&literal, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );

    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    let fluent = crate::call_node(&literal, "setValue", &[RuntimeValue::Float(1e16)]).unwrap();
    assert_eq!(fluent, literal);
    assert_eq!(
        crate::call_node(&literal, "getValue", &[]),
        Ok(RuntimeValue::Float(1e16))
    );
    assert_eq!(
        crate::call_node(&literal, "toString", &[]),
        Ok(RuntimeValue::String("10000000000000000.0".into()))
    );
    assert_eq!(
        crate::call_node(&copy, "toString", &[]),
        Ok(RuntimeValue::String("1.5".into()))
    );
}

#[test]
fn non_finite_values_have_stable_source_spellings() {
    let mut factory = AstFactoryContext::default();
    for (value, expected) in [
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (-0.0, "-0.0"),
    ] {
        let literal = factory
            .create("FloatLiteral", &[RuntimeValue::Float(value)])
            .unwrap();
        assert_eq!(
            crate::call_node(&literal, "toString", &[]),
            Ok(RuntimeValue::String(expected.into()))
        );
        let RuntimeValue::Float(actual) = crate::call_node(&literal, "getValue", &[]).unwrap()
        else {
            panic!("FloatLiteral.getValue did not return Float");
        };
        assert_eq!(actual.to_bits(), value.to_bits());
    }
}

#[test]
fn factory_and_setter_enforce_the_declared_value_type() {
    let mut factory = AstFactoryContext::default();
    for result in [
        factory.create("FloatLiteral", &[]),
        factory.create("FloatLiteral", &[RuntimeValue::Int(1)]),
        factory.create(
            "FloatLiteral",
            &[RuntimeValue::Float(1.0), RuntimeValue::Float(2.0)],
        ),
    ] {
        assert!(matches!(
            result,
            Err(AstError::InvalidAstOperation { operation, .. })
                if operation == "FloatLiteral.create"
        ));
    }
    let literal = factory
        .create("FloatLiteral", &[RuntimeValue::Float(1.0)])
        .unwrap();
    assert!(matches!(
        crate::call_node(&literal, "setValue", &[RuntimeValue::Int(1)]),
        Err(AstError::InvalidAstOperation { operation, .. })
            if operation == "FloatLiteral.setValue"
    ));
}
