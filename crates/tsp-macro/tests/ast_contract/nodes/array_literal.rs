//! Contract coverage for `ArrayLiteral`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn array_literal_create_holes_clone_detachment_and_rendering() {
    let mut factory = AstFactoryContext::default();
    let first = crate::int_literal(1);
    let second = crate::identifier("value");
    let node = factory
        .create(
            "ArrayLiteral",
            &[RuntimeValue::array(vec![
                first.clone(),
                RuntimeValue::Undefined,
                second.clone(),
            ])],
        )
        .unwrap();

    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::ArrayLiteral);
    assert_runtime_eq!(
        crate::get_property(&node, "elements"),
        RuntimeValue::array(vec![first.clone(), RuntimeValue::Undefined, second.clone()])
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("[1, , value]".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &second,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("[1, , changed]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("[1, , value]".into())
    );

    let empty = crate::make_node("ArrayLiteral", &[]);
    let trailing_hole = crate::make_node(
        "ArrayLiteral",
        &[RuntimeValue::array(vec![
            crate::int_literal(2),
            RuntimeValue::Undefined,
        ])],
    );
    let only_hole = crate::make_node(
        "ArrayLiteral",
        &[RuntimeValue::array(vec![RuntimeValue::Undefined])],
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("[]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&trailing_hole, "toString", &[]),
        RuntimeValue::String("[2, ,]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&only_hole, "toString", &[]),
        RuntimeValue::String("[,]".into())
    );
}

#[test]
fn array_literal_rejects_invalid_elements_readonly_writes_and_unknown_members() {
    for result in [
        crate::make_result(
            "ArrayLiteral",
            &[RuntimeValue::array(vec![]), RuntimeValue::Undefined],
        ),
        crate::make_result("ArrayLiteral", &[RuntimeValue::String("elements".into())]),
        crate::make_result(
            "ArrayLiteral",
            &[RuntimeValue::array(vec![crate::type_reference("Int", &[])])],
        ),
    ] {
        crate::assert_invalid(result, "ArrayLiteral.create");
    }

    let node = crate::make_node("ArrayLiteral", &[]);
    assert!(matches!(
        crate::set_property(&node, "elements", RuntimeValue::array(vec![])),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&node, "getElements", &[]),
        "ArrayLiteral",
        "getElements",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "setElements", &[]),
        "ArrayLiteral",
        "setElements",
    );
}
