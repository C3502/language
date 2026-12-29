//! Contract coverage for `TypeMatch`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn type_match_subject_arms_clone_and_nested_rendering() {
    let subject = crate::type_reference("Input", &[]);
    let pattern = crate::type_reference("String", &[]);
    let body = crate::type_reference("Text", &[]);
    let arm = crate::make_node("TypeMatchArm", &[pattern.clone(), body.clone()]);
    let block = crate::bridged_node(AstNodeKind::BlockStatement, "{ Input }", 0, 9);
    let block_arm = crate::make_node("TypeMatchArm", &[crate::keyword_type(0), block.clone()]);
    let type_match = crate::make_node(
        "TypeMatch",
        &[
            subject.clone(),
            RuntimeValue::array(vec![arm.clone(), block_arm.clone()]),
        ],
    );
    assert_eq!(
        type_match.ast_node().unwrap().kind(),
        AstNodeKind::TypeMatch
    );
    assert_runtime_eq!(
        crate::call_node(&type_match, "getSubject", &[]),
        subject.clone()
    );
    let arms = crate::get_property(&type_match, "arms").unwrap();
    let arms = arms.as_sequence().unwrap();
    assert_eq!(arms.borrow().len(), 2);
    crate::assert_runtime_value_eq(&arms.borrow()[0], &arm);
    crate::assert_runtime_value_eq(&arms.borrow()[1], &block_arm);
    assert_runtime_eq!(
        crate::call_node(&type_match, "toString", &[]),
        RuntimeValue::String("match (Input) { String => Text, unknown => { Input } }".into())
    );

    let copy = crate::call_node(&type_match, "clone", &[]).unwrap();
    let original_subject = crate::call_node(&type_match, "getSubject", &[]).unwrap();
    crate::call_node(
        &original_subject,
        "setTarget",
        &[crate::identifier("Changed")],
    )
    .unwrap();
    let original_arms = crate::get_property(&type_match, "arms").unwrap();
    let original_arm = original_arms.as_sequence().unwrap().borrow()[0].clone();
    let original_pattern = crate::call_node(&original_arm, "getPattern", &[]).unwrap();
    crate::call_node(&original_pattern, "setTarget", &[crate::identifier("Int")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&type_match, "toString", &[]),
        RuntimeValue::String("match (Changed) { Int => Text, unknown => { Input } }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("match (Input) { String => Text, unknown => { Input } }".into())
    );

    let replacement = crate::keyword_type(2);
    assert_runtime_eq!(
        crate::call_node(
            &type_match,
            "setSubject",
            std::slice::from_ref(&replacement)
        ),
        type_match.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&type_match, "getSubject", &[]),
        replacement
    );
}

#[test]
fn type_match_rejects_bad_subject_arms_and_readonly_arm_writes() {
    let ty = crate::type_reference("T", &[]);
    let arm = crate::make_node("TypeMatchArm", &[ty.clone(), ty.clone()]);
    crate::assert_invalid(crate::make_result("TypeMatch", &[]), "TypeMatch.create");
    crate::assert_invalid(
        crate::make_result("TypeMatch", &[crate::identifier("not-a-type")]),
        "TypeMatch.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeMatch",
            &[ty.clone(), RuntimeValue::array(vec![ty.clone()])],
        ),
        "TypeMatch.create",
    );
    crate::assert_invalid(
        crate::make_result(
            "TypeMatch",
            &[ty.clone(), RuntimeValue::array(Vec::new()), ty.clone()],
        ),
        "TypeMatch.create",
    );
    let type_match = crate::make_node("TypeMatch", &[ty.clone(), RuntimeValue::array(vec![arm])]);
    crate::assert_invalid(
        crate::call_node(
            &type_match,
            "setSubject",
            &[crate::identifier("not-a-type")],
        ),
        "TypeMatch.setSubject",
    );
    assert!(matches!(
        crate::set_property(&type_match, "arms", RuntimeValue::array(Vec::new())),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&type_match, "getArms", &[]),
        "TypeMatch",
        "getArms",
    );
    crate::assert_undeclared(
        crate::call_node(&type_match, "setArms", &[]),
        "TypeMatch",
        "setArms",
    );
}
