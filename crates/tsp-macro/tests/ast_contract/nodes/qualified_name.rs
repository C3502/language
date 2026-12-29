//! Contract coverage for `QualifiedName`.

use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn qualified_name_children_mutation_clone_and_rendering() {
    let root = crate::identifier("pkg");
    let inner = crate::make_node("QualifiedName", &[root.clone(), crate::identifier("types")]);
    let right = crate::identifier("Box");
    let name = crate::make_node("QualifiedName", &[inner.clone(), right.clone()]);
    assert_eq!(name.ast_node().unwrap().kind(), AstNodeKind::QualifiedName);
    assert_runtime_eq!(crate::call_node(&name, "getLeft", &[]), inner.clone());
    assert_runtime_eq!(crate::call_node(&name, "getRight", &[]), right);
    assert_runtime_eq!(
        crate::call_node(&name, "toString", &[]),
        RuntimeValue::String("pkg.types.Box".into())
    );

    let copy = crate::call_node(&name, "clone", &[]).unwrap();
    let left = crate::call_node(&name, "getLeft", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&left, "setRight", &[crate::identifier("other")]),
        left.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&name, "toString", &[]),
        RuntimeValue::String("pkg.other.Box".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("pkg.types.Box".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&name, "setRight", std::slice::from_ref(&replacement)),
        name.clone()
    );
    assert_runtime_eq!(crate::call_node(&name, "getRight", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&name, "toString", &[]),
        RuntimeValue::String("pkg.other.Next".into())
    );
    let new_left = crate::identifier("root");
    assert_runtime_eq!(
        crate::call_node(&name, "setLeft", std::slice::from_ref(&new_left)),
        name.clone()
    );
    assert_runtime_eq!(crate::call_node(&name, "getLeft", &[]), new_left);
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("pkg.types.Box".into())
    );
}

#[test]
fn qualified_name_validates_inputs_and_members() {
    let id = crate::identifier("ns");
    for result in [
        crate::make_result("QualifiedName", &[]),
        crate::make_result("QualifiedName", std::slice::from_ref(&id)),
        crate::make_result("QualifiedName", &[id.clone(), id.clone(), id.clone()]),
        crate::make_result("QualifiedName", &[RuntimeValue::Int(1), id.clone()]),
        crate::make_result(
            "QualifiedName",
            &[id.clone(), RuntimeValue::String("x".into())],
        ),
    ] {
        crate::assert_invalid(result, "QualifiedName.create");
    }
    let name = crate::make_node("QualifiedName", &[id.clone(), id.clone()]);
    crate::assert_invalid(
        crate::call_node(&name, "setRight", std::slice::from_ref(&name)),
        "QualifiedName.setRight",
    );
    crate::assert_invalid(
        crate::call_node(&name, "setLeft", &[RuntimeValue::Int(1)]),
        "QualifiedName.setLeft",
    );
    crate::assert_invalid(
        crate::call_node(&name, "getRight", &[RuntimeValue::Undefined]),
        "QualifiedName.getRight",
    );
    crate::assert_undeclared(
        crate::call_node(&name, "getTypes", &[]),
        "QualifiedName",
        "getTypes",
    );
    crate::assert_undeclared(crate::get_property(&name, "left"), "QualifiedName", "left");
    assert!(matches!(
        crate::set_property(&name, "right", RuntimeValue::Undefined),
        Err(AstError::UndeclaredMember { .. })
    ));
}
