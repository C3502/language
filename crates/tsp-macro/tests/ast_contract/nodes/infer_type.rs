//! Contract coverage for `InferType`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn infer_type_identifier_constraint_clone_and_rendering() {
    let identifier = crate::identifier("T");
    let constraint = crate::type_reference("Base", &[]);
    let infer = crate::make_node("InferType", &[identifier.clone(), constraint.clone()]);
    assert_eq!(infer.ast_node().unwrap().kind(), AstNodeKind::InferType);
    assert_runtime_eq!(
        crate::call_node(&infer, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&infer, "getConstraint", &[]),
        constraint.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&infer, "toString", &[]),
        RuntimeValue::String("infer T extends Base".into())
    );

    let copy = crate::call_node(&infer, "clone", &[]).unwrap();
    let original_id = crate::call_node(&infer, "getIdentifier", &[]).unwrap();
    crate::call_node(&original_id, "setName", &[RuntimeValue::String("U".into())]).unwrap();
    let original_constraint = crate::call_node(&infer, "getConstraint", &[]).unwrap();
    crate::call_node(
        &original_constraint,
        "setTarget",
        &[crate::identifier("Changed")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&infer, "toString", &[]),
        RuntimeValue::String("infer U extends Changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("infer T extends Base".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&infer, "setIdentifier", std::slice::from_ref(&replacement)),
        infer.clone()
    );
    assert_runtime_eq!(crate::call_node(&infer, "getIdentifier", &[]), replacement);
    crate::call_node(&infer, "setConstraint", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&infer, "getConstraint", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&infer, "toString", &[]),
        RuntimeValue::String("infer Next".into())
    );
    let next_constraint = crate::type_reference("NextBase", &[]);
    assert_runtime_eq!(
        crate::call_node(
            &infer,
            "setConstraint",
            std::slice::from_ref(&next_constraint)
        ),
        infer.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&infer, "toString", &[]),
        RuntimeValue::String("infer Next extends NextBase".into())
    );
}

#[test]
fn infer_type_validates_constraint_identifier_and_arity() {
    let id = crate::identifier("T");
    let ty = crate::type_reference("C", &[]);
    crate::assert_invalid(crate::make_result("InferType", &[]), "InferType.create");
    crate::assert_invalid(
        crate::make_result("InferType", std::slice::from_ref(&ty)),
        "InferType.create",
    );
    crate::assert_invalid(
        crate::make_result("InferType", &[id.clone(), crate::identifier("not-a-type")]),
        "InferType.create",
    );
    crate::assert_invalid(
        crate::make_result("InferType", &[id.clone(), ty.clone(), ty.clone()]),
        "InferType.create",
    );
    let infer = crate::make_node("InferType", std::slice::from_ref(&id));
    crate::assert_invalid(
        crate::call_node(&infer, "setIdentifier", std::slice::from_ref(&ty)),
        "InferType.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&infer, "setConstraint", &[crate::identifier("not-a-type")]),
        "InferType.setConstraint",
    );
    crate::assert_invalid(
        crate::call_node(&infer, "getConstraint", &[ty]),
        "InferType.getConstraint",
    );
    crate::assert_undeclared(
        crate::call_node(&infer, "getType", &[]),
        "InferType",
        "getType",
    );
}
