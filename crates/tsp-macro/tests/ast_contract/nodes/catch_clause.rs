//! Contract coverage for `CatchClause`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render_catch_clauses() {
    let body = crate::make_node("BlockStatement", &[]);
    let pattern = crate::identifier_pattern("error", false);
    let guard = crate::identifier("recoverable");
    let node = crate::make_node(
        "CatchClause",
        &[body.clone(), pattern.clone(), guard.clone()],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::CatchClause);
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body);
    assert_runtime_eq!(crate::call_node(&node, "getPattern", &[]), pattern);
    assert_runtime_eq!(crate::call_node(&node, "getGuard", &[]), guard);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("catch (error) if (recoverable) {}".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    let original_guard = crate::call_node(&node, "getGuard", &[]).unwrap();
    crate::call_node(
        &original_guard,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("catch (error) if (recoverable) {}".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("catch (error) if (changed) {}".into())
    );

    let replacement_body = crate::make_node("BlockStatement", &[]);
    crate::call_node(
        &node,
        "setPattern",
        &[crate::literal_pattern(crate::int_literal(1))],
    )
    .unwrap();
    crate::call_node(&node, "setGuard", &[]).unwrap();
    crate::call_node(&node, "setBody", std::slice::from_ref(&replacement_body)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("catch (1) {}".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getGuard", &[]),
        RuntimeValue::Undefined
    );
    crate::call_node(&node, "setPattern", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("catch {}".into())
    );
}

#[test]
fn catch_rejects_invalid_pattern_guard_body_and_arity() {
    let node = crate::make_node(
        "CatchClause",
        &[
            crate::make_node("BlockStatement", &[]),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    for result in [
        crate::make_result("CatchClause", &[]),
        crate::make_result("CatchClause", &[crate::identifier("not-a-block")]),
        crate::make_result(
            "CatchClause",
            &[
                crate::make_node("BlockStatement", &[]),
                crate::identifier("not-a-pattern"),
            ],
        ),
        crate::make_result(
            "CatchClause",
            &[
                crate::make_node("BlockStatement", &[]),
                crate::wildcard_pattern(),
                crate::make_node("ReturnStatement", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "CatchClause.create");
    }
    crate::assert_invalid(
        crate::call_node(&node, "setPattern", &[crate::identifier("x")]),
        "CatchClause.setPattern",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setGuard",
            &[crate::make_node("BlockStatement", &[])],
        ),
        "CatchClause.setGuard",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("x")]),
        "CatchClause.setBody",
    );
    assert!(matches!(
        crate::get_property(&node, "guard"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
