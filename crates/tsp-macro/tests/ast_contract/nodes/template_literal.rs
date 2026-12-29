//! Contract coverage for `TemplateLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn template_literal_quasis_interpolations_tag_render_and_clone() {
    let mut factory = AstFactoryContext::default();
    let value = crate::identifier("value");
    let rest = crate::identifier("rest");
    let first = crate::make_node("Interpolation", std::slice::from_ref(&value));
    let second = crate::make_node("Interpolation", &[rest.clone(), RuntimeValue::Bool(true)]);
    let tag = crate::identifier("html");
    let node = factory
        .create(
            "TemplateLiteral",
            &[
                RuntimeValue::array(vec![
                    RuntimeValue::String("hello ".into()),
                    RuntimeValue::String(", ".into()),
                    RuntimeValue::String("!".into()),
                ]),
                RuntimeValue::array(vec![first.clone(), second.clone()]),
                tag.clone(),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::TemplateLiteral
    );
    assert_runtime_eq!(
        crate::get_property(&node, "quasis"),
        RuntimeValue::array(vec![
            RuntimeValue::String("hello ".into()),
            RuntimeValue::String(", ".into()),
            RuntimeValue::String("!".into()),
        ])
    );
    assert_runtime_eq!(
        crate::get_property(&node, "interpolations"),
        RuntimeValue::array(vec![first, second])
    );
    assert_runtime_eq!(crate::call_node(&node, "getTag", &[]), tag.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("html`hello ${value}, ${...rest}!`".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&value, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    crate::call_node(&rest, "setName", &[RuntimeValue::String("items".into())]).unwrap();
    crate::call_node(&tag, "setName", &[RuntimeValue::String("render".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("render`hello ${changed}, ${...items}!`".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("html`hello ${value}, ${...rest}!`".into())
    );
}

#[test]
fn template_literal_tag_setters_escaping_defaults_and_invalid_usage() {
    let plain = crate::make_node("TemplateLiteral", &[]);
    assert_runtime_eq!(
        crate::call_node(&plain, "toString", &[]),
        RuntimeValue::String("``".into())
    );
    assert_runtime_eq!(
        crate::call_node(&plain, "getTag", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&plain, "quasis"),
        RuntimeValue::array(vec![])
    );

    let escaped = crate::make_node(
        "TemplateLiteral",
        &[RuntimeValue::array(vec![RuntimeValue::String(
            "a`b${c}\\d\r".into(),
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&escaped, "toString", &[]),
        RuntimeValue::String("`a\\`b\\${c}\\\\d\\r`".into())
    );

    let tag = crate::identifier("tag");
    assert_runtime_eq!(
        crate::call_node(&plain, "setTag", std::slice::from_ref(&tag)),
        plain.clone()
    );
    assert_runtime_eq!(crate::call_node(&plain, "getTag", &[]), tag);
    crate::call_node(&plain, "setTag", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&plain, "getTag", &[]),
        RuntimeValue::Undefined
    );
    crate::call_node(&plain, "setTag", &[RuntimeValue::Undefined]).unwrap();

    for result in [
        crate::make_result(
            "TemplateLiteral",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "TemplateLiteral",
            &[RuntimeValue::array(vec![RuntimeValue::Int(1)])],
        ),
        crate::make_result("TemplateLiteral", &[RuntimeValue::String("quasis".into())]),
        crate::make_result(
            "TemplateLiteral",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![crate::identifier("not-an-interpolation")]),
            ],
        ),
        crate::make_result(
            "TemplateLiteral",
            &[
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "TemplateLiteral.create");
    }

    crate::assert_invalid(
        crate::call_node(&plain, "setTag", &[crate::type_reference("Int", &[])]),
        "TemplateLiteral.setTag",
    );
    crate::assert_invalid(
        crate::call_node(
            &plain,
            "setTag",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        "TemplateLiteral.setTag",
    );
    crate::assert_invalid(
        crate::call_node(&plain, "getTag", &[RuntimeValue::Undefined]),
        "TemplateLiteral.getTag",
    );
    assert!(matches!(
        crate::set_property(&plain, "quasis", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&plain, "getQuasis", &[]),
        "TemplateLiteral",
        "getQuasis",
    );
}
