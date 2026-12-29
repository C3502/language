//! Contract coverage for `TypePattern`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn type_pattern_reads_mutates_renders_and_detaches_nested_nodes() {
    let element = crate::type_reference("Item", &[]);
    let boxed = crate::type_reference("Box", &[element]);
    let name = crate::identifier("value");
    let pattern = crate::make_node(
        "TypePattern",
        &[boxed.clone(), name.clone(), RuntimeValue::Bool(true)],
    );
    assert_eq!(pattern.ast_node().unwrap().kind(), AstNodeKind::TypePattern);
    assert_runtime_eq!(crate::call_node(&pattern, "getType", &[]), boxed);
    assert_runtime_eq!(crate::call_node(&pattern, "getIdentifier", &[]), name);
    assert_runtime_eq!(
        crate::get_property(&pattern, "isMutable"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("(let value: Box<Item>)".into())
    );

    let copy = crate::call_node(&pattern, "clone", &[]).unwrap();
    let original_name = crate::call_node(&pattern, "getIdentifier", &[]).unwrap();
    crate::call_node(
        &original_name,
        "setName",
        &[RuntimeValue::String("changed".into())],
    )
    .unwrap();
    let original_type = crate::call_node(&pattern, "getType", &[]).unwrap();
    crate::call_node(&original_type, "setTarget", &[crate::identifier("Changed")]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("(let changed: Changed<Item>)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("(let value: Box<Item>)".into())
    );

    assert_runtime_eq!(
        crate::call_node(&pattern, "setIdentifier", &[RuntimeValue::Undefined]),
        pattern.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "getIdentifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("Changed<Item>".into())
    );

    let next_name = crate::identifier("next");
    assert_runtime_eq!(
        crate::call_node(&pattern, "setIdentifier", std::slice::from_ref(&next_name)),
        pattern.clone()
    );
    let next_type = crate::type_reference("Pair", &[crate::type_reference("Int", &[])]);
    assert_runtime_eq!(
        crate::call_node(&pattern, "setType", std::slice::from_ref(&next_type)),
        pattern.clone()
    );
    assert_runtime_eq!(crate::call_node(&pattern, "getIdentifier", &[]), next_name);
    assert_runtime_eq!(crate::call_node(&pattern, "getType", &[]), next_type);
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("(let next: Pair<Int>)".into())
    );

    assert_eq!(
        crate::set_property(&pattern, "isMutable", RuntimeValue::Bool(false)),
        Ok(())
    );
    assert_runtime_eq!(
        crate::call_node(&pattern, "toString", &[]),
        RuntimeValue::String("(next: Pair<Int>)".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("(let value: Box<Item>)".into())
    );

    let bare = crate::make_node(
        "TypePattern",
        &[
            crate::type_reference("Int", &[]),
            RuntimeValue::Undefined,
            RuntimeValue::Undefined,
        ],
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "getIdentifier", &[]),
        RuntimeValue::Undefined
    );
    assert_runtime_eq!(
        crate::get_property(&bare, "isMutable"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&bare, "toString", &[]),
        RuntimeValue::String("Int".into())
    );
}

#[test]
fn type_pattern_rejects_wrong_types_arity_and_unknown_members() {
    let ty = crate::type_reference("Int", &[]);
    let name = crate::identifier("value");
    for result in [
        crate::make_result("TypePattern", &[]),
        crate::make_result("TypePattern", std::slice::from_ref(&name)),
        crate::make_result(
            "TypePattern",
            &[ty.clone(), RuntimeValue::String("value".into())],
        ),
        crate::make_result(
            "TypePattern",
            &[
                ty.clone(),
                name.clone(),
                RuntimeValue::String("true".into()),
            ],
        ),
        crate::make_result(
            "TypePattern",
            &[
                ty.clone(),
                name.clone(),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(true),
            ],
        ),
    ] {
        crate::assert_invalid(result, "TypePattern.create");
    }

    let pattern = crate::make_node("TypePattern", &[ty.clone(), name.clone()]);
    crate::assert_invalid(
        crate::call_node(&pattern, "getType", std::slice::from_ref(&name)),
        "TypePattern.getType",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setType", &[]),
        "TypePattern.setType",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setType", std::slice::from_ref(&name)),
        "TypePattern.setType",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setType", &[ty.clone(), ty.clone()]),
        "TypePattern.setType",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "getIdentifier", std::slice::from_ref(&name)),
        "TypePattern.getIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setIdentifier", std::slice::from_ref(&ty)),
        "TypePattern.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&pattern, "setIdentifier", &[name.clone(), name]),
        "TypePattern.setIdentifier",
    );
    crate::assert_invalid(
        crate::set_property(&pattern, "isMutable", RuntimeValue::Int(1)),
        "TypePattern.isMutable",
    );
    crate::assert_undeclared(
        crate::get_property(&pattern, "typeNode"),
        "TypePattern",
        "typeNode",
    );
    crate::assert_undeclared(
        crate::call_node(&pattern, "getMutable", &[]),
        "TypePattern",
        "getMutable",
    );
}
