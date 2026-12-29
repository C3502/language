//! Contract coverage for `LiteralType`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn literal_type_renders_and_mutates_each_supported_literal() {
    let cases = [
        (RuntimeValue::Int(-7), "-7"),
        (RuntimeValue::Float(1.0), "1.0"),
        (
            RuntimeValue::String("a\"b\nc\\d".into()),
            "\"a\\\"b\\nc\\\\d\"",
        ),
        (RuntimeValue::Bool(true), "true"),
    ];
    for (value, expected) in cases {
        let literal = crate::literal_type(value.clone());
        assert_eq!(literal.ast_node().unwrap().kind(), AstNodeKind::LiteralType);
        assert_runtime_eq!(crate::call_node(&literal, "getValue", &[]), value.clone());
        assert_runtime_eq!(
            crate::call_node(&literal, "toString", &[]),
            RuntimeValue::String(expected.into())
        );
        let copy = crate::call_node(&literal, "clone", &[]).unwrap();
        let replacement = RuntimeValue::Bool(false);
        assert_runtime_eq!(
            crate::call_node(&literal, "setValue", std::slice::from_ref(&replacement)),
            literal.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&literal, "getValue", &[]),
            replacement.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&literal, "toString", &[]),
            RuntimeValue::String("false".into())
        );
        assert_runtime_eq!(crate::call_node(&copy, "getValue", &[]), value);
    }
}

#[test]
fn literal_type_rejects_nonliteral_values_and_bad_arity() {
    let valid = crate::literal_type(RuntimeValue::Int(1));
    for value in [
        RuntimeValue::Null,
        RuntimeValue::Undefined,
        RuntimeValue::array(Vec::new()),
        crate::identifier("not-a-literal"),
    ] {
        crate::assert_invalid(
            crate::make_result("LiteralType", &[value]),
            "LiteralType.create",
        );
    }
    crate::assert_invalid(crate::make_result("LiteralType", &[]), "LiteralType.create");
    crate::assert_invalid(
        crate::make_result("LiteralType", &[RuntimeValue::Int(1), RuntimeValue::Int(2)]),
        "LiteralType.create",
    );
    crate::assert_invalid(
        crate::call_node(&valid, "setValue", &[RuntimeValue::Null]),
        "LiteralType.setValue",
    );
    crate::assert_invalid(
        crate::call_node(&valid, "getValue", &[RuntimeValue::Undefined]),
        "LiteralType.getValue",
    );
    crate::assert_undeclared(crate::get_property(&valid, "value"), "LiteralType", "value");
    assert!(matches!(
        crate::call_node(&valid, "getKind", &[]),
        Err(AstError::UndeclaredMember { .. })
    ));
}
