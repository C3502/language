//! Contract coverage for `RegExpLiteral`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn reg_exp_literal_creates_mutates_clones_and_renders_source() {
    let literal = crate::make_node("RegExpLiteral", &[RuntimeValue::String("a+b".into())]);
    assert_eq!(
        literal.ast_node().unwrap().kind(),
        AstNodeKind::RegExpLiteral
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "getPattern", &[]),
        RuntimeValue::String("a+b".into())
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "getFlags", &[]),
        RuntimeValue::String(String::new())
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "toString", &[]),
        RuntimeValue::String("/a+b/".into())
    );

    let copy = crate::call_node(&literal, "clone", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(
            &literal,
            "setPattern",
            &[RuntimeValue::String("changed".into())],
        ),
        literal.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "setFlags", &[RuntimeValue::String("gi".into())],),
        literal.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "getPattern", &[]),
        RuntimeValue::String("changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "getFlags", &[]),
        RuntimeValue::String("gi".into())
    );
    assert_runtime_eq!(
        crate::call_node(&literal, "toString", &[]),
        RuntimeValue::String("/changed/gi".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("/a+b/".into())
    );

    let with_flags = crate::make_node(
        "RegExpLiteral",
        &[
            RuntimeValue::String("x|y".into()),
            RuntimeValue::String("i".into()),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&with_flags, "toString", &[]),
        RuntimeValue::String("/x|y/i".into())
    );
    let explicit_default = crate::make_node(
        "RegExpLiteral",
        &[RuntimeValue::String("z".into()), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&explicit_default, "getFlags", &[]),
        RuntimeValue::String(String::new())
    );
}

#[test]
fn reg_exp_literal_rejects_wrong_types_arity_and_undeclared_values() {
    for result in [
        crate::make_result("RegExpLiteral", &[]),
        crate::make_result("RegExpLiteral", &[RuntimeValue::Int(1)]),
        crate::make_result(
            "RegExpLiteral",
            &[RuntimeValue::String("pattern".into()), RuntimeValue::Int(1)],
        ),
        crate::make_result(
            "RegExpLiteral",
            &[
                RuntimeValue::String("pattern".into()),
                RuntimeValue::String("g".into()),
                RuntimeValue::String("extra".into()),
            ],
        ),
    ] {
        crate::assert_invalid(result, "RegExpLiteral.create");
    }
    let literal = crate::make_node(
        "RegExpLiteral",
        &[
            RuntimeValue::String("pattern".into()),
            RuntimeValue::String("g".into()),
        ],
    );
    crate::assert_invalid(
        crate::call_node(
            &literal,
            "getPattern",
            &[RuntimeValue::String("extra".into())],
        ),
        "RegExpLiteral.getPattern",
    );
    crate::assert_invalid(
        crate::call_node(&literal, "setPattern", &[]),
        "RegExpLiteral.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(&literal, "setPattern", &[RuntimeValue::Bool(true)]),
        "RegExpLiteral.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(
            &literal,
            "getFlags",
            &[RuntimeValue::String("extra".into())],
        ),
        "RegExpLiteral.getFlags",
    );
    crate::assert_invalid(
        crate::call_node(&literal, "setFlags", &[]),
        "RegExpLiteral.setFlags",
    );
    crate::assert_invalid(
        crate::call_node(&literal, "setFlags", &[RuntimeValue::Null]),
        "RegExpLiteral.setFlags",
    );
    crate::assert_undeclared(
        crate::call_node(&literal, "getValue", &[]),
        "RegExpLiteral",
        "getValue",
    );
    crate::assert_undeclared(
        crate::call_node(&literal, "setValue", &[RuntimeValue::String("x".into())]),
        "RegExpLiteral",
        "setValue",
    );
}
