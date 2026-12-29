//! Contract coverage for `ArrayPattern`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn array_pattern_preserves_holes_rest_nesting_and_clone_detachment() {
    let first = crate::literal_pattern(crate::int_literal(1));
    let nested_element = crate::literal_pattern(crate::int_literal(2));
    let nested = crate::make_node(
        "ArrayPattern",
        &[RuntimeValue::array(vec![nested_element.clone()])],
    );
    let rest = crate::identifier_pattern("rest", false);
    let pattern = crate::make_node(
        "ArrayPattern",
        &[
            RuntimeValue::array(vec![first.clone(), RuntimeValue::Undefined, nested.clone()]),
            rest.clone(),
        ],
    );
    assert_eq!(
        pattern.ast_node().unwrap().kind(),
        AstNodeKind::ArrayPattern
    );
    assert_runtime_eq!(
        crate::get_property(&pattern, "elements"),
        RuntimeValue::array(vec![first, RuntimeValue::Undefined, nested.clone(),])
    );
    assert_runtime_eq!(crate::call_node(&pattern, "getRest", &[]), rest.clone());
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("[1, , [2], ...rest]".into())
    );

    let empty = crate::make_node("ArrayPattern", &[]);
    assert_runtime_eq!(
        crate::get_property(&empty, "elements"),
        RuntimeValue::array(Vec::new())
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "getRest", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("[]".into())
    );

    let trailing_hole_with_rest = crate::make_node(
        "ArrayPattern",
        &[
            RuntimeValue::array(vec![
                crate::literal_pattern(crate::int_literal(3)),
                RuntimeValue::Undefined,
            ]),
            crate::identifier_pattern("tail", false),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&trailing_hole_with_rest, "toString", &[]),
        RuntimeValue::String("[3, , ...tail]".into())
    );

    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
    let original_elements = crate::get_property(&pattern, "elements").unwrap();
    let borrowed = original_elements.as_sequence().unwrap();
    let original_first = borrowed.borrow()[0].clone();
    let original_nested = borrowed.borrow()[2].clone();
    let original_first_literal = crate::call_node(&original_first, "getLiteral", &[]).unwrap();
    crate::call_node(&original_first_literal, "setValue", &[RuntimeValue::Int(7)]).unwrap();
    let original_nested_elements = crate::get_property(&original_nested, "elements").unwrap();
    let original_nested_element =
        original_nested_elements.as_sequence().unwrap().borrow()[0].clone();
    let original_nested_literal =
        crate::call_node(&original_nested_element, "getLiteral", &[]).unwrap();
    crate::call_node(
        &original_nested_literal,
        "setValue",
        &[RuntimeValue::Int(8)],
    )
    .unwrap();
    let original_rest = crate::call_node(&pattern, "getRest", &[]).unwrap();
    crate::call_node(
        &original_rest,
        "setIdentifier",
        &[crate::identifier("tail")],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("[7, , [8], ...tail]".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("[1, , [2], ...rest]".into())
    );

    assert_runtime_eq!(
        crate::call_node(&pattern, "setRest", &[crate::wildcard_pattern()],),
        pattern.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("[7, , [8], ..._]".into())
    );
    assert_runtime_eq!(crate::call_node(&pattern, "setRest", &[]), pattern.clone());
    assert_runtime_eq!(
        crate::call_node(&pattern, "getRest", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("[7, , [8]]".into())
    );
}

#[test]
fn array_pattern_validates_elements_rest_and_readonly_properties() {
    let element = crate::literal_pattern(crate::int_literal(1));
    let rest = crate::wildcard_pattern();
    for result in [
        crate::make_result("ArrayPattern", &[crate::identifier("not-a-pattern")]),
        crate::make_result(
            "ArrayPattern",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-pattern",
            )])],
        ),
        crate::make_result(
            "ArrayPattern",
            &[
                RuntimeValue::array(vec![element.clone()]),
                crate::identifier("not-a-pattern"),
            ],
        ),
        crate::make_result(
            "ArrayPattern",
            &[
                RuntimeValue::array(vec![element.clone()]),
                rest.clone(),
                rest.clone(),
            ],
        ),
    ] {
        crate::assert_invalid(result, "ArrayPattern.create");
    }

    let optional = crate::make_node(
        "ArrayPattern",
        &[RuntimeValue::Undefined, RuntimeValue::Undefined],
    );
    assert_runtime_eq!(
        crate::get_property(&optional, "elements"),
        RuntimeValue::array(Vec::new())
    );
    assert_runtime_eq!(
        crate::call_node(&optional, "getRest", &[]),
        RuntimeValue::Undefined
    );

    let pattern = crate::make_node(
        "ArrayPattern",
        &[RuntimeValue::array(vec![element, RuntimeValue::Undefined])],
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setRest", &[crate::identifier("not-a-pattern")]),
        "ArrayPattern.setRest",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setRest", &[rest.clone(), rest.clone()]),
        "ArrayPattern.setRest",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "getRest", std::slice::from_ref(&rest)),
        "ArrayPattern.getRest",
    );
    assert!(matches!(
        crate::set_property(&pattern, "elements", RuntimeValue::array(Vec::new()),),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::get_property(&pattern, "rest"),
        "ArrayPattern",
        "rest",
    );
    assert!(matches!(
        crate::set_property(&pattern, "rest", rest),
        Err(AstError::UndeclaredMember { .. })
    ));
}
