//! Contract coverage for `EnumPattern`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn enum_pattern_reads_mutates_renders_and_detaches_expression_and_arguments() {
    let expression = crate::identifier("Choice.Value");
    let argument = crate::literal_pattern(crate::int_literal(1));
    let wildcard = crate::wildcard_pattern();
    let pattern = crate::make_node(
        "EnumPattern",
        &[
            expression.clone(),
            RuntimeValue::array(vec![argument.clone(), wildcard.clone()]),
            RuntimeValue::Bool(true),
        ],
    );
    assert_eq!(pattern.ast_node().unwrap().kind(), AstNodeKind::EnumPattern);
    assert_runtime_eq!(
        crate::call_node(&pattern, "getEnumExpression", &[]),
        expression
    );
    assert_runtime_eq!(
        crate::get_property(&pattern, "arguments"),
        RuntimeValue::array(vec![argument.clone(), wildcard.clone()])
    );
    assert_runtime_eq!(
        crate::get_property(&pattern, "isTagged"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("Choice.Value(1, _)".into())
    );

    let untagged = crate::make_node(
        "EnumPattern",
        &[
            crate::identifier("Choice.Empty"),
            RuntimeValue::array(vec![argument.clone()]),
        ],
    );
    assert_runtime_eq!(
        crate::get_property(&untagged, "isTagged"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&untagged, "toString", &[]),
        RuntimeValue::String("Choice.Empty".into())
    );
    let tagged_without_arguments = crate::make_node(
        "EnumPattern",
        &[
            crate::identifier("Choice.Empty"),
            RuntimeValue::Undefined,
            RuntimeValue::Bool(true),
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&tagged_without_arguments, "toString", &[]),
        RuntimeValue::String("Choice.Empty()".into())
    );

    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
    let original_expression = crate::call_node(&pattern, "getEnumExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("Changed.Other".into())],
    )
    .unwrap();
    let original_arguments = crate::get_property(&pattern, "arguments").unwrap();
    let original_argument = original_arguments.as_sequence().unwrap().borrow()[0].clone();
    let original_literal = crate::call_node(&original_argument, "getLiteral", &[]).unwrap();
    crate::call_node(&original_literal, "setValue", &[RuntimeValue::Int(9)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("Changed.Other(9, _)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("Choice.Value(1, _)".into())
    );

    let replacement = crate::identifier("Next.Variant");
    assert_runtime_eq!(
        crate::call_node(
            &pattern,
            "setEnumExpression",
            std::slice::from_ref(&replacement),
        ),
        pattern.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "getEnumExpression", &[]),
        replacement
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("Next.Variant(9, _)".into())
    );

    assert_eq!(
        crate::set_property(&pattern, "isTagged", RuntimeValue::Bool(false)),
        Ok(())
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("Next.Variant".into())
    );
    assert_runtime_eq!(
        crate::get_property(&pattern, "arguments"),
        RuntimeValue::array(vec![original_argument, wildcard])
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("Choice.Value(1, _)".into())
    );
}

#[test]
fn enum_pattern_rejects_wrong_expression_arguments_types_and_readonly_writes() {
    let expression = crate::identifier("Choice.Value");
    let argument = crate::wildcard_pattern();
    for result in [
        crate::make_result("EnumPattern", &[]),
        crate::make_result("EnumPattern", &[crate::type_reference("Int", &[])]),
        crate::make_result(
            "EnumPattern",
            &[expression.clone(), crate::identifier("not-a-pattern")],
        ),
        crate::make_result(
            "EnumPattern",
            &[
                expression.clone(),
                RuntimeValue::array(vec![crate::identifier("not-a-pattern")]),
            ],
        ),
        crate::make_result(
            "EnumPattern",
            &[
                expression.clone(),
                RuntimeValue::array(vec![argument.clone()]),
                RuntimeValue::String("true".into()),
            ],
        ),
        crate::make_result(
            "EnumPattern",
            &[
                expression.clone(),
                RuntimeValue::array(vec![argument.clone()]),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(true),
            ],
        ),
    ] {
        crate::assert_invalid(result, "EnumPattern.create");
    }

    let pattern = crate::make_node(
        "EnumPattern",
        &[
            expression.clone(),
            RuntimeValue::array(vec![argument.clone()]),
            RuntimeValue::Bool(true),
        ],
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "getEnumExpression",
            std::slice::from_ref(&argument),
        ),
        "EnumPattern.getEnumExpression",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setEnumExpression", &[]),
        "EnumPattern.setEnumExpression",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setEnumExpression",
            &[crate::type_reference("Int", &[])],
        ),
        "EnumPattern.setEnumExpression",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setEnumExpression",
            &[crate::literal_pattern(crate::int_literal(1))],
        ),
        "EnumPattern.setEnumExpression",
    );
    crate::assert_invalid(
        crate::call_node(
            &pattern,
            "setEnumExpression",
            &[expression.clone(), expression],
        ),
        "EnumPattern.setEnumExpression",
    );
    crate::assert_invalid(
        crate::set_property(&pattern, "isTagged", RuntimeValue::Undefined),
        "EnumPattern.isTagged",
    );
    assert!(matches!(
        crate::set_property(&pattern, "arguments", RuntimeValue::array(Vec::new()),),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::get_property(&pattern, "enumExpression"),
        "EnumPattern",
        "enumExpression",
    );
    crate::assert_undeclared(
        crate::call_node(&pattern, "getArguments", &[]),
        "EnumPattern",
        "getArguments",
    );
}
