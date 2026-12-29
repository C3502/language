//! Contract coverage for `MacroDeclaration`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

#[test]
fn macro_declaration_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Expand");
    let type_identifier = crate::identifier("T");
    let type_parameter = crate::make_node("TypeParameter", std::slice::from_ref(&type_identifier));
    let value = crate::identifier("value");
    let pattern = crate::make_node(
        "IdentifierPattern",
        &[value.clone(), RuntimeValue::Bool(false)],
    );
    let parameter = crate::make_node("Parameter", &[pattern, crate::type_reference("Int", &[])]);
    let body = crate::make_node(
        "BlockStatement",
        &[RuntimeValue::array(vec![crate::make_node(
            "ReturnStatement",
            std::slice::from_ref(&value),
        )])],
    );
    let node = crate::make_node(
        "MacroDeclaration",
        &[
            identifier.clone(),
            RuntimeValue::array(vec![parameter]),
            body,
            RuntimeValue::array(vec![type_parameter]),
        ],
    );
    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::MacroDeclaration
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getReturnType", &[]),
        RuntimeValue::Undefined
    );
    assert_eq!(
        crate::call_node(&node, "getBody", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::BlockStatement
    );
    assert_runtime_eq!(
        crate::get_property(&node, "isAsync"),
        RuntimeValue::Bool(false)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("macro Expand<T>(value: Int) { return value; }".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(
        &type_identifier,
        "setName",
        &[RuntimeValue::String("U".into())],
    )
    .unwrap();
    crate::call_node(&value, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("macro Changed<U>(changed: Int) { return changed; }".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("macro Expand<T>(value: Int) { return value; }".into())
    );

    let return_type = crate::type_reference("Int", &[]);
    crate::call_node(&node, "setReturnType", std::slice::from_ref(&return_type)).unwrap();
    crate::set_property(&node, "isAsync", RuntimeValue::Bool(true)).unwrap();
    crate::set_property(&node, "isExported", RuntimeValue::Bool(true)).unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getReturnType", &[]), return_type);
    assert_runtime_eq!(
        crate::get_property(&node, "isAsync"),
        RuntimeValue::Bool(true)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String(
            "export async macro Changed<U>(changed: Int): Int { return changed; }".into()
        )
    );
    crate::call_node(&node, "setReturnType", &[]).unwrap();
    crate::call_node(&node, "setBody", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("export async macro Changed<U>(changed: Int);".into())
    );
}

#[test]
fn macro_declaration_rejects_invalid_factory_and_member_arguments() {
    for result in [
        crate::make_result("MacroDeclaration", &[]),
        crate::make_result(
            "MacroDeclaration",
            &[crate::identifier("M"), crate::identifier("not-parameters")],
        ),
        crate::make_result(
            "MacroDeclaration",
            &[
                crate::identifier("M"),
                RuntimeValue::Undefined,
                crate::identifier("not-a-body"),
            ],
        ),
        crate::make_result(
            "MacroDeclaration",
            &[
                crate::identifier("M"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("not-type-parameters"),
            ],
        ),
        crate::make_result(
            "MacroDeclaration",
            &[
                crate::identifier("M"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
            ],
        ),
    ] {
        crate::assert_invalid(result, "MacroDeclaration.create");
    }
    let node = crate::make_node("MacroDeclaration", &[crate::identifier("M")]);
    crate::assert_invalid(
        crate::call_node(&node, "setIdentifier", &[]),
        "MacroDeclaration.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setReturnType", &[crate::identifier("not-a-type")]),
        "MacroDeclaration.setReturnType",
    );
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[crate::identifier("not-a-body")]),
        "MacroDeclaration.setBody",
    );
    crate::assert_undeclared(
        crate::get_property(&node, "statements"),
        "MacroDeclaration",
        "statements",
    );
}
