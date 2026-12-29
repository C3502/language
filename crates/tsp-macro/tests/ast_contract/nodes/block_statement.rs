//! Contract coverage for `BlockStatement`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_read_clone_and_render_block_statements() {
    let expression = crate::make_node("ExpressionStatement", &[crate::identifier("run")]);
    let returned = crate::make_node("ReturnStatement", &[crate::identifier("value")]);
    let block = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![
            expression.clone(),
            returned.clone(),
        ])],
    );
    assert_eq!(
        block.ast_node().unwrap().kind(),
        AstNodeKind::BlockStatement
    );
    assert_runtime_eq!(
        crate::get_property(&block, "statements"),
        RuntimeValue::array(vec![expression, returned])
    );
    assert_runtime_eq!(
        crate::call_node(&block, "toString", &[]),
        RuntimeValue::String("{ run; return value; }".into())
    );

    let empty = crate::make_node("BlockStatement", &[]);
    assert_runtime_eq!(
        crate::call_node(&empty, "toString", &[]),
        RuntimeValue::String("{}".into())
    );
}

#[test]
fn block_accepts_bridged_statements_and_detaches_children() {
    let bridged = crate::bridged_node(AstNodeKind::BlockStatement, "{ Keep() }", 0, 10);
    let block = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![bridged.clone()])],
    );
    assert_runtime_eq!(
        crate::call_node(&block, "toString", &[]),
        RuntimeValue::String("{ { Keep() } }".into())
    );

    let statement = crate::make_node("ExpressionStatement", &[crate::identifier("x")]);
    let source = crate::make_node("BlockStatement", &[RuntimeValue::array(vec![statement])]);
    let copy = crate::call_node(&source, "clone", &[]).unwrap();
    let original_statements = crate::get_property(&source, "statements").unwrap();
    let original_statement = original_statements.as_sequence().unwrap().borrow()[0].clone();
    let original_expression = crate::call_node(&original_statement, "getExpression", &[]).unwrap();
    crate::call_node(
        &original_expression,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&source, "toString", &[]),
        RuntimeValue::String("{ changed; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("{ x; }".into())
    );
}

#[test]
fn block_rejects_invalid_members_children_and_arity() {
    for result in [
        crate::make_result("BlockStatement", &[RuntimeValue::Bool(true)]),
        crate::make_result(
            "BlockStatement",
            &[RuntimeValue::array(vec![crate::identifier(
                "not-a-statement",
            )])],
        ),
        crate::make_result(
            "BlockStatement",
            &[
                RuntimeValue::array(Vec::new()),
                RuntimeValue::array(Vec::new()),
            ],
        ),
    ] {
        crate::assert_invalid(result, "BlockStatement.create");
    }
    let block = crate::make_node("BlockStatement", &[]);
    assert!(matches!(
        crate::set_property(&block, "statements", RuntimeValue::array(Vec::new())),
        Err(AstError::InvalidAstOperation { .. })
    ));
    crate::assert_undeclared(
        crate::call_node(&block, "getStatements", &[]),
        "BlockStatement",
        "getStatements",
    );
}
