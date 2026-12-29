//! Contract coverage for `IfStatement`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_if_statements() {
    let condition = crate::identifier("ready");
    let then_branch = crate::make_node("ReturnStatement", &[crate::int_literal(1)]);
    let else_branch = crate::make_node("ReturnStatement", &[crate::int_literal(0)]);
    let node = crate::make_node(
        "IfStatement",
        &[condition.clone(), then_branch.clone(), else_branch.clone()],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::IfStatement);
    assert_runtime_eq!(crate::call_node(&node, "getCondition", &[]), condition);
    assert_runtime_eq!(crate::call_node(&node, "getThenBranch", &[]), then_branch);
    assert_runtime_eq!(crate::call_node(&node, "getElseBranch", &[]), else_branch);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("if (ready) return 1; else return 0;".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_condition = crate::call_node(&node, "getCondition", &[]).unwrap();
    crate::call_node(
        &original_condition,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("if (ready) return 1; else return 0;".into())
    );
    assert!(crate::call_node(&node, "toString", &[])
        .unwrap()
        .stringify()
        .contains("changed"));

    crate::call_node(&node, "setCondition", &[crate::identifier("next")]).unwrap();
    crate::call_node(
        &node,
        "setThenBranch",
        &[crate::make_node("BlockStatement", &[])],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("if (next) {} else return 0;".into())
    );
    assert_runtime_eq!(crate::call_node(&node, "setElseBranch", &[]), node.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "getElseBranch", &[]),
        RuntimeValue::Undefined
    );
}

#[test]
fn if_accepts_bridged_statements_and_rejects_wrong_kinds() {
    let bridged_branch = crate::bridged_node(AstNodeKind::BlockStatement, "{ Keep() }", 0, 10);
    let node = crate::make_node("IfStatement", &[crate::identifier("ok"), bridged_branch]);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("if (ok) { Keep() }".into())
    );
    for result in [
        crate::make_result("IfStatement", &[crate::identifier("ok")]),
        crate::make_result(
            "IfStatement",
            &[
                crate::identifier_pattern("not-expression", false),
                crate::make_node("BlockStatement", &[]),
            ],
        ),
        crate::make_result(
            "IfStatement",
            &[crate::identifier("ok"), crate::identifier("not-statement")],
        ),
        crate::make_result(
            "IfStatement",
            &[
                crate::identifier("ok"),
                crate::make_node("BlockStatement", &[]),
                crate::identifier("not-statement"),
            ],
        ),
    ] {
        crate::assert_invalid(result, "IfStatement.create");
    }
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setCondition",
            &[crate::make_node("BlockStatement", &[])],
        ),
        "IfStatement.setCondition",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setThenBranch", &[crate::identifier("x")]),
        "IfStatement.setThenBranch",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getAlternative", &[]),
        "IfStatement",
        "getAlternative",
    );
}
