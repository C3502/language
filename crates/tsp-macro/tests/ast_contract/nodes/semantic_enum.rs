//! Contract coverage for `Type.Enum`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
enum Maybe<T> { Some(T) }
enum Plain { A, B }
function target(value: Maybe<Int>, plain: Plain): Int { return 0 }
"#;

#[test]
fn enum_kind_tag_and_arguments_come_from_the_registry() {
    let tagged = support::parameter_type(SOURCE, "value");
    assert_eq!(tagged.ast_node().unwrap().kind(), AstNodeKind::TypeEnum);
    assert_eq!(
        support::invoke(&tagged, "getDeclaration", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::EnumDeclaration
    );
    assert_eq!(
        support::property(&tagged, "isTagged").unwrap(),
        RuntimeValue::Bool(true)
    );
    let args = support::element_types(&support::property(&tagged, "typeArguments").unwrap());
    assert_eq!(args.len(), 1);
    let plain = support::parameter_type(SOURCE, "plain");
    assert_eq!(
        support::property(&plain, "isTagged").unwrap(),
        RuntimeValue::Bool(false)
    );
    assert!(
        support::element_types(&support::property(&plain, "typeArguments").unwrap()).is_empty()
    );
}

#[test]
fn enum_properties_are_readonly_and_base_methods_work() {
    let mut views = support::parameter_types(SOURCE);
    let first = views.remove(0);
    assert_eq!(first.ast_node().unwrap().kind(), AstNodeKind::TypeEnum);
    support::assert_type_methods(&first);
    support::assert_invalid(
        support::write(&first, "isTagged", RuntimeValue::Bool(false)),
        "Type.Enum.isTagged",
    );
    support::assert_invalid(
        support::write(&first, "typeArguments", RuntimeValue::array(Vec::new())),
        "Type.Enum.typeArguments",
    );
    support::assert_invalid(
        support::invoke(&first, "getDeclaration", &[RuntimeValue::Int(0)]),
        "Type.Enum.getDeclaration",
    );
}
