//! Contract coverage for `EnumMember`.

use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

fn parameter(name: &str) -> RuntimeValue {
    crate::make_node(
        "Parameter",
        &[
            crate::identifier_pattern(name, false),
            crate::type_reference("Int", &[]),
        ],
    )
}

#[test]
fn enum_member_create_members_render_and_clone_detach() {
    let identifier = crate::identifier("Value");
    let parameters = vec![parameter("payload")];
    let initializer = crate::int_literal(1);
    let node = crate::make_node(
        "EnumMember",
        &[
            identifier.clone(),
            RuntimeValue::array(parameters.clone()),
            initializer.clone(),
        ],
    );
    assert_eq!(node.ast_node().unwrap().kind(), AstNodeKind::EnumMember);
    assert_runtime_eq!(
        crate::call_node(&node, "getIdentifier", &[]),
        identifier.clone()
    );
    assert_runtime_eq!(
        crate::get_property(&node, "parameters"),
        RuntimeValue::array(parameters)
    );
    assert_runtime_eq!(
        crate::call_node(&node, "getInitializer", &[]),
        initializer.clone()
    );
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Value(payload: Int) = 1".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(
        &identifier,
        "setName",
        &[RuntimeValue::String("Changed".into())],
    )
    .unwrap();
    crate::call_node(&initializer, "setValue", &[RuntimeValue::Int(2)]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("Changed(payload: Int) = 2".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("Value(payload: Int) = 1".into())
    );

    let replacement = crate::identifier("Next");
    assert_runtime_eq!(
        crate::call_node(&node, "setIdentifier", std::slice::from_ref(&replacement)),
        node.clone()
    );
    let next_initializer = crate::identifier("seed");
    crate::call_node(
        &node,
        "setInitializer",
        std::slice::from_ref(&next_initializer),
    )
    .unwrap();
    assert_runtime_eq!(crate::call_node(&node, "getIdentifier", &[]), replacement);
    assert_runtime_eq!(
        crate::call_node(&node, "getInitializer", &[]),
        next_initializer
    );
    crate::call_node(&node, "setInitializer", &[]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "getInitializer", &[]),
        RuntimeValue::Undefined
    );
}

#[test]
fn enum_member_supports_constant_and_empty_tagged_forms_and_validates_usage() {
    let constant = crate::make_node("EnumMember", &[crate::identifier("None")]);
    assert_runtime_eq!(
        crate::call_node(&constant, "toString", &[]),
        RuntimeValue::String("None".into())
    );
    let tagged = crate::make_node(
        "EnumMember",
        &[crate::identifier("Nothing"), RuntimeValue::array(vec![])],
    );
    assert_runtime_eq!(
        crate::call_node(&tagged, "toString", &[]),
        RuntimeValue::String("Nothing()".into())
    );
    for result in [
        crate::make_result("EnumMember", &[]),
        crate::make_result(
            "EnumMember",
            &[
                crate::identifier("A"),
                RuntimeValue::Undefined,
                RuntimeValue::Undefined,
                crate::identifier("extra"),
            ],
        ),
        crate::make_result("EnumMember", &[crate::type_reference("A", &[])]),
        crate::make_result(
            "EnumMember",
            &[crate::identifier("A"), crate::identifier("not-parameters")],
        ),
        crate::make_result(
            "EnumMember",
            &[
                crate::identifier("A"),
                RuntimeValue::Undefined,
                crate::type_reference("Int", &[]),
            ],
        ),
    ] {
        crate::assert_invalid(result, "EnumMember.create");
    }
    crate::assert_invalid(
        crate::call_node(&constant, "setIdentifier", &[]),
        "EnumMember.setIdentifier",
    );
    crate::assert_invalid(
        crate::call_node(
            &constant,
            "setInitializer",
            &[crate::type_reference("Int", &[])],
        ),
        "EnumMember.setInitializer",
    );
    crate::assert_undeclared(
        crate::get_property(&constant, "tagged"),
        "EnumMember",
        "tagged",
    );
}
