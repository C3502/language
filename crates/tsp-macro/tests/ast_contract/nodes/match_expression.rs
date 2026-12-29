//! Contract coverage for `MatchExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn match_expression_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let subject = crate::identifier("value");
    let guard = crate::identifier("flag");
    let body = crate::identifier("one");
    let first_arm = crate::make_node(
        "MatchArm",
        &[
            crate::literal_pattern(crate::int_literal(1)),
            body.clone(),
            guard.clone(),
        ],
    );
    let second_arm = crate::make_node(
        "MatchArm",
        &[
            crate::wildcard_pattern(),
            crate::make_node(
                "BlockStatement",
                &[RuntimeValue::array(vec![crate::make_node(
                    "ReturnStatement",
                    &[crate::int_literal(0)],
                )])],
            ),
        ],
    );
    let node = factory
        .create(
            "MatchExpression",
            &[
                subject.clone(),
                RuntimeValue::array(vec![first_arm.clone(), second_arm.clone()]),
            ],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::MatchExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getSubject", &[]), subject.clone());
    assert_runtime_eq!(
        crate::get_property(&node, "arms"),
        RuntimeValue::array(vec![first_arm, second_arm])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("match (value) { 1 if (flag) => one, _ => { return 0; } }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&subject, "setName", &[RuntimeValue::String("input".into())]).unwrap();
    crate::call_node(&guard, "setName", &[RuntimeValue::String("ready".into())]).unwrap();
    crate::call_node(&body, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "match (input) { 1 if (ready) => changed, _ => { return 0; } }".into()
        )
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("match (value) { 1 if (flag) => one, _ => { return 0; } }".into())
    );

    let replacement = crate::identifier("next");
    assert_runtime_eq!(
        crate::call_node(&node, "setSubject", std::slice::from_ref(&replacement)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getSubject", &[]), replacement);
}

#[test]
fn match_expression_defaults_optional_arms_and_invalid_usage() {
    let subject = crate::identifier("value");
    let empty = crate::make_node("MatchExpression", std::slice::from_ref(&subject));
    assert_runtime_eq!(
        crate::get_property(&empty, "arms"),
        RuntimeValue::array(vec![])
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("match (value) {}".into())
    );
    let undefined_arms = crate::make_node(
        "MatchExpression",
        &[subject.clone(), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&undefined_arms, "toString", &[]),
        RuntimeValue::String("match (value) {}".into())
    );

    for result in [
        crate::make_result("MatchExpression", &[]),
        crate::make_result(
            "MatchExpression",
            &[
                subject.clone(),
                RuntimeValue::array(vec![]),
                RuntimeValue::array(vec![]),
            ],
        ),
        crate::make_result("MatchExpression", &[crate::type_reference("Int", &[])]),
        crate::make_result(
            "MatchExpression",
            &[subject.clone(), RuntimeValue::String("arms".into())],
        ),
        crate::make_result(
            "MatchExpression",
            &[
                subject.clone(),
                RuntimeValue::array(vec![crate::identifier("not-an-arm")]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "MatchExpression.create");
    }

    crate::assert_invalid(
        crate::call_node(&empty, "setSubject", &[crate::type_reference("Int", &[])]),
        "MatchExpression.setSubject",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "setSubject", &[]),
        "MatchExpression.setSubject",
    );
    crate::assert_invalid(
        crate::call_node(&empty, "getSubject", &[RuntimeValue::Undefined]),
        "MatchExpression.getSubject",
    );
    assert!(matches!(
        crate::set_property(&empty, "arms", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&empty, "getArms", &[]),
        "MatchExpression",
        "getArms",
    );
}
