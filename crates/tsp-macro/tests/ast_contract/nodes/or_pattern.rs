//! Contract coverage for `OrPattern`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn or_pattern_reads_nested_children_renders_and_detaches_deeply() {
    let first_literal = crate::int_literal(1);
    let first = crate::literal_pattern(first_literal.clone());
    let boxed = crate::type_reference("Box", &[]);
    let binding = crate::identifier("value");
    let second = crate::make_node(
        "TypePattern",
        &[boxed, binding.clone(), RuntimeValue::Bool(false)],
    );
    let pattern = crate::make_node(
        "OrPattern",
        &[RuntimeValue::array(vec![first.clone(), second.clone()])],
    );
    assert_eq!(pattern.ast_node().unwrap().kind(), AstNodeKind::OrPattern);
    assert_runtime_eq!(
        crate::get_property(&pattern, "patterns"),
        RuntimeValue::array(vec![first.clone(), second])
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("1 | (value: Box)".into())
    );

    let empty = crate::make_node("OrPattern", &[]);
    assert_runtime_eq!(
        crate::get_property(&empty, "patterns"),
        RuntimeValue::array(Vec::new())
    );
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String(String::new())
    );
    let explicit_empty = crate::make_node("OrPattern", &[RuntimeValue::Undefined]);
    assert_runtime_eq!(
        crate::get_property(&explicit_empty, "patterns"),
        RuntimeValue::array(Vec::new())
    );

    let nested = crate::make_node(
        "OrPattern",
        &[RuntimeValue::array(vec![
            pattern.clone(),
            crate::wildcard_pattern(),
        ])],
    );
    assert_runtime_eq!(
        crate::call_node(&nested, "toString", &[]),
        RuntimeValue::String("1 | (value: Box) | _".into())
    );

    let copy = crate::call_node(&nested, "clone", &[]).unwrap();
    let copy_patterns = crate::get_property(&copy, "patterns").unwrap();
    assert_ne!(
        copy_patterns.as_sequence().unwrap().borrow()[0],
        pattern,
        "clone must recursively detach pattern children"
    );
    crate::call_node(&first_literal, "setValue", &[RuntimeValue::Int(9)]).unwrap();
    crate::call_node(
        &binding,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&nested, "toString", &[]),
        RuntimeValue::String("9 | (changed: Box) | _".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("1 | (value: Box) | _".into())
    );
}

#[test]
fn or_pattern_rejects_non_patterns_and_has_no_mutators() {
    let literal = crate::literal_pattern(crate::int_literal(1));
    for result in [
        crate::make_result("OrPattern", &[crate::identifier("not-a-pattern")]),
        crate::make_result(
            "OrPattern",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-pattern",
            )])],
        ),
        crate::make_result(
            "OrPattern",
            &[RuntimeValue::array(vec![RuntimeValue::Undefined])],
        ),
        crate::make_result(
            "OrPattern",
            &[
                RuntimeValue::array(vec![literal.clone()]),
                RuntimeValue::array(vec![literal.clone()]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "OrPattern.create");
    }
    let pattern = crate::make_node("OrPattern", &[RuntimeValue::array(vec![literal])]);
    assert!(matches!(
        crate::set_property(&pattern, "patterns", RuntimeValue::array(Vec::new()),),
        Err(tsp_macro::macro_ast::AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&pattern, "getPatterns", &[]),
        "OrPattern",
        "getPatterns",
    );
    crate::assert_undeclared(
        crate::call_node(&pattern, "setPatterns", &[]),
        "OrPattern",
        "setPatterns",
    );
}
