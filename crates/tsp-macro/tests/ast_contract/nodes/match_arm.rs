//! Contract coverage for `MatchArm`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn match_arm_create_members_render_and_clone_detaches_children() {
    let mut factory = AstFactoryContext::default();
    let pattern = crate::identifier_pattern("value", false);
    let guard = crate::identifier("flag");
    let body = crate::identifier("result");
    let node = factory
        .create("MatchArm", &[pattern.clone(), body.clone(), guard.clone()])
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::MatchArm);
    assert_runtime_eq!(crate::call_node(&node, "getPattern", &[]), pattern.clone());
    assert_runtime_eq!(crate::call_node(&node, "getGuard", &[]), guard.clone());
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("value if (flag) => result".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&pattern, "setIdentifier", &[crate::identifier("next")]).unwrap();
    crate::call_node(&guard, "setName", &[RuntimeValue::String("ready".into())]).unwrap();
    crate::call_node(&body, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("next if (ready) => changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("value if (flag) => result".into())
    );

    let replacement = crate::identifier_pattern("other", false);
    assert_runtime_eq!(
        crate::call_node(&node, "setPattern", std::slice::from_ref(&replacement)),
        node.clone()
    );
    let block = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            &[crate::int_literal(2)],
        )])],
    );
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&block)),
        node.clone()
    );
    crate::call_node(&node, "setGuard", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getGuard", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("other => { return 2; }".into())
    );
}

#[test]
fn match_arm_defaults_optional_guard_and_invalid_usage() {
    let pattern = crate::identifier_pattern("value", false);
    let body = crate::int_literal(1);
    let no_guard = crate::make_node(
        "MatchArm",
        &[pattern.clone(), body.clone(), RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::call_node(&no_guard, "getGuard", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&no_guard, "toString", &[]),
        RuntimeValue::String("value => 1".into())
    );
    crate::call_node(&no_guard, "setGuard", &[RuntimeValue::Undefined]).unwrap();

    for result in [
        crate::make_result("MatchArm", &[]),
        crate::make_result("MatchArm", std::slice::from_ref(&pattern)),
        crate::make_result(
            "MatchArm",
            &[
                pattern.clone(),
                body.clone(),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
        crate::make_result(
            "MatchArm",
            &[crate::identifier("not-a-pattern"), body.clone()],
        ),
        crate::make_result(
            "MatchArm",
            &[pattern.clone(), crate::type_reference("Int", &[])],
        ),
        crate::make_result(
            "MatchArm",
            &[
                pattern.clone(),
                body.clone(),
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "MatchArm.create");
    }

    crate::assert_invalid(
        crate::call_node(
            &no_guard,
            "setPattern",
            &[crate::identifier("not-a-pattern")],
        ),
        "MatchArm.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(&no_guard, "setBody", &[crate::type_reference("Int", &[])]),
        "MatchArm.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&no_guard, "setGuard", &[crate::type_reference("Int", &[])]),
        "MatchArm.setGuard",
    );
    crate::assert_invalid(
        crate::call_node(&no_guard, "getPattern", &[RuntimeValue::Undefined]),
        "MatchArm.getPattern",
    );
    crate::assert_invalid(
        crate::call_node(&no_guard, "setBody", &[body.clone(), body.clone()]),
        "MatchArm.setBody",
    );
    crate::assert_undeclared(
        crate::call_node(&no_guard, "getValue", &[]),
        "MatchArm",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&no_guard, "pattern"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
