//! Contract coverage for `SuperExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let node = factory.create("SuperExpression", &[]).unwrap();
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::SuperExpression
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("super".into())
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getSourcePosition", &[]),
        RuntimeValue::Undefined
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    assert!(!std::rc::Rc::ptr_eq(
        &node.ast_handle().unwrap(),
        &copy.ast_handle().unwrap()
    ));
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("super".into())
    );
}

#[test]
fn rejects_arguments_and_unknown_members() {
    let node = crate::make_node("SuperExpression", &[]);
    crate::assert_invalid(
        crate::make_result("SuperExpression", &[RuntimeValue::Int(0)]),
        "SuperExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "clone", &[RuntimeValue::Int(0)]),
        "SuperExpression.clone",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getValue", &[]),
        "SuperExpression",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&node, "isSuper"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
