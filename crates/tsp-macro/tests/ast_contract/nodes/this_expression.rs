//! Contract coverage for `ThisExpression`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let node = factory.create("ThisExpression", &[]).unwrap();
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::ThisExpression);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("this".into())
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
        RuntimeValue::String("this".into())
    );
}

#[test]
fn rejects_arguments_and_unknown_members() {
    let node = crate::make_node("ThisExpression", &[]);
    crate::assert_invalid(
        crate::make_result("ThisExpression", &[RuntimeValue::Int(0)]),
        "ThisExpression.create",
    );
    crate::assert_invalid(
        crate::call_node(&node, "toString", &[RuntimeValue::Int(0)]),
        "ThisExpression.toString",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getValue", &[]),
        "ThisExpression",
        "getValue",
    );
    assert!(matches!(
        crate::get_property(&node, "isThis"),
        Err(AstError::UndeclaredMember { .. })
    ));
}
