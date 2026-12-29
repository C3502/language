//! Contract coverage for `Type.Interface`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
interface Base<T> { inherited: T }
interface Shape<T> extends Base<T> { value: T; render(): String }
function target(value: Shape<Int>): Shape<Int> { return value }
"#;

#[test]
fn interface_declaration_arguments_bases_and_members_are_backed() {
    let interface = support::parameter_type(SOURCE, "value");
    assert_eq!(
        interface.ast_node().unwrap().kind(),
        AstNodeKind::TypeInterface
    );
    support::assert_type_methods(&interface);
    assert_eq!(
        support::invoke(&interface, "getDeclaration", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::InterfaceDeclaration
    );
    let args = support::element_types(&support::property(&interface, "typeArguments").unwrap());
    assert_eq!(args.len(), 1);
    assert_eq!(
        support::text(&support::invoke(&args[0], "getName", &[]).unwrap()),
        "Int"
    );
    let bases =
        support::element_types(&support::invoke(&interface, "getBaseInterfaces", &[]).unwrap());
    assert_eq!(bases.len(), 1);
    assert_eq!(
        bases[0].ast_node().unwrap().kind(),
        AstNodeKind::TypeInterface
    );
    let names = support::element_types(&support::invoke(&interface, "getMembers", &[]).unwrap())
        .iter()
        .map(|member| support::text(&support::invoke(member, "getName", &[]).unwrap()).to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, ["inherited", "render", "value"]);
    let member = support::invoke(
        &interface,
        "getMember",
        &[RuntimeValue::String("value".into())],
    )
    .unwrap();
    assert_eq!(
        support::invoke(&member, "getType", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::TypeKeyword
    );
}

#[test]
fn interface_negative_examples_are_typed_contract_failures() {
    let interface = support::parameter_type(SOURCE, "value");
    assert_eq!(
        support::invoke(
            &interface,
            "getMember",
            &[RuntimeValue::String("nope".into())]
        )
        .unwrap(),
        RuntimeValue::Undefined
    );
    support::assert_invalid(
        support::write(&interface, "typeArguments", RuntimeValue::array(Vec::new())),
        "Type.Interface.typeArguments",
    );
    support::assert_invalid(
        support::invoke(&interface, "getMember", &[]),
        "Type.Interface.getMember",
    );
    assert!(matches!(
        support::property(&interface, "getBaseType"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
