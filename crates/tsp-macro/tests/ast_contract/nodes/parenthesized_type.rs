//! Contract coverage for `ParenthesizedType`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn parenthesized_type_mutates_clones_and_renders() {
    let a = crate::type_reference("A", &[]);
    let b = crate::type_reference("B", &[]);
    let inner = crate::make_node(
        "UnionType",
        &[RuntimeValue::array(vec![a.clone(), b.clone()])],
    );
    let parenthesized = crate::make_node("ParenthesizedType", std::slice::from_ref(&inner));
    assert_eq!(
        parenthesized.ast_node().unwrap().kind(),
        AstNodeKind::ParenthesizedType
    );
    assert_runtime_eq!(
        crate::call_node(&parenthesized, "getType", &[]),
        inner.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&parenthesized, "toString", &[]),
        RuntimeValue::String("(A | B)".into())
    );
    let copy = crate::call_node(&parenthesized, "clone", &[]).unwrap();
    let original_inner = crate::call_node(&parenthesized, "getType", &[]).unwrap();
    let members = crate::get_property(&original_inner, "types").unwrap();
    let first = members.as_sequence().unwrap().borrow()[0].clone();
    crate::call_node(&first, "setTarget", &[crate::identifier("Changed")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&parenthesized, "toString", &[]),
        RuntimeValue::String("(Changed | B)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("(A | B)".into())
    );
    let replacement = crate::keyword_type(1);
    assert_runtime_eq!(
        crate::call_node(
            &parenthesized,
            "setType",
            std::slice::from_ref(&replacement)
        ),
        parenthesized.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&parenthesized, "getType", &[]),
        replacement
    );
    assert_runtime_eq!(
        crate::call_node(&parenthesized, "toString", &[]),
        RuntimeValue::String("(never)".into())
    );
}

#[test]
fn parenthesized_type_rejects_non_types_and_bad_arity() {
    let ty = crate::keyword_type(0);
    crate::assert_invalid(
        crate::make_result("ParenthesizedType", &[]),
        "ParenthesizedType.create",
    );
    crate::assert_invalid(
        crate::make_result("ParenthesizedType", &[crate::identifier("x")]),
        "ParenthesizedType.create",
    );
    crate::assert_invalid(
        crate::make_result("ParenthesizedType", &[ty.clone(), ty.clone()]),
        "ParenthesizedType.create",
    );
    let parenthesized = crate::make_node("ParenthesizedType", std::slice::from_ref(&ty));
    crate::assert_invalid(
        crate::call_node(&parenthesized, "setType", &[crate::identifier("x")]),
        "ParenthesizedType.setType",
    );
    crate::assert_invalid(
        crate::call_node(&parenthesized, "getType", &[ty]),
        "ParenthesizedType.getType",
    );
    crate::assert_undeclared(
        crate::call_node(&parenthesized, "getTypeNode", &[]),
        "ParenthesizedType",
        "getTypeNode",
    );
}
