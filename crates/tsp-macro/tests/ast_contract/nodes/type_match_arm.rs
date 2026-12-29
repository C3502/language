//! Contract coverage for `TypeMatchArm`.

use tsp_macro::macro_ast::AstError;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn type_match_arm_guards_body_block_clone_and_rendering() {
    let pattern = crate::type_reference("A", &[]);
    let body = crate::type_reference("B", &[]);
    let guard = crate::type_reference("G", &[]);
    let arm = crate::make_node(
        "TypeMatchArm",
        &[pattern.clone(), body.clone(), guard.clone()],
    );
    assert_eq!(arm.ast_node().unwrap().kind(), AstNodeKind::TypeMatchArm);
    assert_runtime_eq!(crate::call_node(&arm, "getPattern", &[]), pattern.clone());
    assert_runtime_eq!(crate::call_node(&arm, "getBody", &[]), body.clone());
    assert_runtime_eq!(crate::call_node(&arm, "getGuard", &[]), guard.clone());
    assert_runtime_eq!(
        crate::call_node(&arm, "toString", &[]),
        RuntimeValue::String("A if G => B".into())
    );

    let copy = crate::call_node(&arm, "clone", &[]).unwrap();
    let original_pattern = crate::call_node(&arm, "getPattern", &[]).unwrap();
    crate::call_node(&original_pattern, "setTarget", &[crate::identifier("P")]).unwrap();
    let original_body = crate::call_node(&arm, "getBody", &[]).unwrap();
    crate::call_node(&original_body, "setTarget", &[crate::identifier("X")]).unwrap();
    let original_guard = crate::call_node(&arm, "getGuard", &[]).unwrap();
    crate::call_node(&original_guard, "setTarget", &[crate::identifier("Y")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&arm, "toString", &[]),
        RuntimeValue::String("P if Y => X".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("A if G => B".into())
    );

    let block = crate::bridged_node(AstNodeKind::BlockStatement, "{ X }", 0, 5);
    assert_runtime_eq!(
        crate::call_node(&arm, "setBody", std::slice::from_ref(&block)),
        arm.clone()
    );
    assert_runtime_eq!(crate::call_node(&arm, "getBody", &[]), block);
    assert_runtime_eq!(
        crate::call_node(&arm, "toString", &[]),
        RuntimeValue::String("P if Y => { X }".into())
    );
    crate::call_node(&arm, "setGuard", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&arm, "getGuard", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&arm, "toString", &[]),
        RuntimeValue::String("P => { X }".into())
    );
    let replacement = crate::type_reference("Next", &[]);
    assert_runtime_eq!(
        crate::call_node(&arm, "setPattern", std::slice::from_ref(&replacement)),
        arm.clone()
    );
    let next_body = crate::type_reference("Result", &[]);
    assert_runtime_eq!(
        crate::call_node(&arm, "setBody", std::slice::from_ref(&next_body)),
        arm.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&arm, "toString", &[]),
        RuntimeValue::String("Next => Result".into())
    );
}

#[test]
fn type_match_arm_rejects_invalid_patterns_guards_bodies_and_arity() {
    let ty = crate::type_reference("T", &[]);
    crate::assert_invalid(
        crate::make_result("TypeMatchArm", &[]),
        "TypeMatchArm.create",
    );
    crate::assert_invalid(
        crate::make_result("TypeMatchArm", std::slice::from_ref(&ty)),
        "TypeMatchArm.create",
    );
    crate::assert_invalid(
        crate::make_result("TypeMatchArm", &[crate::identifier("pattern"), ty.clone()]),
        "TypeMatchArm.create",
    );
    crate::assert_invalid(
        crate::make_result("TypeMatchArm", &[ty.clone(), crate::identifier("body")]),
        "TypeMatchArm.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeMatchArm",
            &[ty.clone(), ty.clone(), crate::identifier("guard")],
        ),
        "TypeMatchArm.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeMatchArm",
            &[ty.clone(), ty.clone(), ty.clone(), ty.clone()],
        ),
        "TypeMatchArm.create",
    );
    let arm = crate::make_node("TypeMatchArm", &[ty.clone(), ty.clone()]);
    crate::assert_invalid(
        crate::call_node(&arm, "setPattern", &[crate::identifier("not-a-type")]),
        "TypeMatchArm.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(&arm, "setGuard", &[crate::identifier("not-a-type")]),
        "TypeMatchArm.setGuard",
    );
    crate::assert_invalid(
        crate::call_node(&arm, "setBody", &[crate::identifier("not-a-body")]),
        "TypeMatchArm.setBody",
    );
    assert!(matches!(
        crate::set_property(&arm, "guard", RuntimeValue::Undefined),
        Err(AstError::UndeclaredMember { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&arm, "getIdentifier", &[]),
        "TypeMatchArm",
        "getIdentifier",
    );
}
