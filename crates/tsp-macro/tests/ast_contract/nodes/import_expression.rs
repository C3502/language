//! Contract coverage for `ImportExpression`.

use tsp_macro::macro_ast::{AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn import_expression_create_members_escaping_and_clone_detachment() {
    let mut factory = AstFactoryContext::default();
    let node = factory
        .create(
            "ImportExpression",
            &[RuntimeValue::String("pkg/mod".into())],
        )
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::ImportExpression
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getFrom", &[]),
        RuntimeValue::String("pkg/mod".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import(\"pkg/mod\")".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "setFrom", &[RuntimeValue::String("./other".into())]),
        node.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import(\"./other\")".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("import(\"pkg/mod\")".into())
    );

    crate::call_node(
        &node,
        "setFrom",
        &[RuntimeValue::String("./a\"b\\c\n".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getFrom", &[]),
        RuntimeValue::String("./a\"b\\c\n".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("import(\"./a\\\"b\\\\c\\n\")".into())
    );
}

#[test]
fn import_expression_invalid_arguments_and_unknown_members() {
    for result in [
        crate::make_result("ImportExpression", &[]),
        crate::make_result(
            "ImportExpression",
            &[
                RuntimeValue::String("a".into()),
                RuntimeValue::String("b".into()),
            ],
        ),
        crate::make_result("ImportExpression", &[RuntimeValue::Int(1)]),
        crate::make_result("ImportExpression", &[crate::string_literal("a")]),
    ] {
        crate::assert_invalid(result, "ImportExpression.create");
    }

    let node = crate::make_node("ImportExpression", &[RuntimeValue::String("a".into())]);
    crate::assert_invalid(
        crate::call_node(&node, "setFrom", &[]),
        "ImportExpression.setFrom",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setFrom", &[RuntimeValue::Int(1)]),
        "ImportExpression.setFrom",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setFrom",
            &[
                RuntimeValue::String("a".into()),
                RuntimeValue::String("b".into()),
            ],
        ),
        "ImportExpression.setFrom",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getFrom", &[RuntimeValue::Undefined]),
        "ImportExpression.getFrom",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getSource", &[]),
        "ImportExpression",
        "getSource",
    );
}
