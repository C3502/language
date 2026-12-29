//! Contract coverage for `LiteralPattern`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

fn literals() -> Vec<(RuntimeValue, String)> {
    vec![
        (crate::int_literal(42), "42".into()),
        (crate::string_literal("line\n"), "\"line\\n\"".into()),
        (
            crate::make_node("BooleanLiteral", &[RuntimeValue::Bool(true)]),
            "true".into(),
        ),
        (
            crate::make_node("FloatLiteral", &[RuntimeValue::Float(1.5)]),
            "1.5".into(),
        ),
        (
            crate::make_node(
                "RegExpLiteral",
                &[
                    RuntimeValue::String("a+b".into()),
                    RuntimeValue::String("gi".into()),
                ],
            ),
            "/a+b/gi".into(),
        ),
        (crate::make_node("NullLiteral", &[]), "null".into()),
        (
            crate::make_node("UndefinedLiteral", &[]),
            "undefined".into(),
        ),
    ]
}

#[test]
fn literal_pattern_composes_with_every_literal_kind_and_renders_its_value() {
    for (literal, spelling) in literals() {
        let pattern = crate::make_node("LiteralPattern", std::slice::from_ref(&literal));
        assert_eq!(
            pattern.ast_node().unwrap().kind(),
            AstNodeKind::LiteralPattern
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "getLiteral", &[]),
            literal.clone()
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "toString", &[]),
            RuntimeValue::String(spelling)
        );
        assert_runtime_eq!(
            crate::call_node(&pattern, "getSourcePosition", &[]),
            RuntimeValue::Undefined
        );
    }
}

#[test]
fn literal_pattern_setter_and_clone_detach_literal_children() {
    let literal = crate::string_literal("before");
    let pattern = crate::make_node("LiteralPattern", std::slice::from_ref(&literal));
    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();

    let original_literal = crate::call_node(&pattern, "getLiteral", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(
            &original_literal,
            "setValue",
            &[RuntimeValue::String("original".into())],
        ),
        original_literal
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("\"original\"".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("\"before\"".into())
    );

    let replacement = crate::int_literal(7);
    assert_runtime_eq!(
        crate::call_node(&pattern, "setLiteral", std::slice::from_ref(&replacement)),
        pattern.clone()
    );
    assert_runtime_eq!(crate::call_node(&pattern, "getLiteral", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("7".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("\"before\"".into())
    );
}

#[test]
fn literal_pattern_rejects_non_literals_wrong_arity_and_off_contract_members() {
    let literal = crate::int_literal(1);
    for result in [
        crate::make_result("LiteralPattern", &[]),
        crate::make_result("LiteralPattern", &[RuntimeValue::Int(1)]),
        crate::make_result("LiteralPattern", &[crate::identifier("not-a-literal")]),
        crate::make_result("LiteralPattern", &[literal.clone(), literal.clone()]),
    ] {
        crate::assert_invalid(result, "LiteralPattern.create");
    }
    let pattern = crate::make_node("LiteralPattern", std::slice::from_ref(&literal));
    crate::assert_invalid(
        crate::call_node(&pattern, "getLiteral", std::slice::from_ref(&literal)),
        "LiteralPattern.getLiteral",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setLiteral", &[]),
        "LiteralPattern.setLiteral",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setLiteral",
            &[crate::identifier("not-a-literal")],
        ),
        "LiteralPattern.setLiteral",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setLiteral", &[literal.clone(), literal]),
        "LiteralPattern.setLiteral",
    );
    crate::assert_undeclared(
        crate::get_property(&pattern, "literal"),
        "LiteralPattern",
        "literal",
    );
    assert!(matches!(
        crate::set_property(&pattern, "literal", crate::int_literal(2)),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
