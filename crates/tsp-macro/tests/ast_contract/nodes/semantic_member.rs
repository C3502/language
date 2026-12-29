//! Contract coverage for `Type.Member`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
class Box {
  public readonly value: Int = 0
  protected optional?: String
  public static count: Int = 0
  private call(input: String): Boolean { return true }
}
function target(box: Box): Int { return box.value }
"#;

fn member(name: &str) -> RuntimeValue {
    let class = support::parameter_type(SOURCE, "box");
    support::invoke(&class, "getMember", &[RuntimeValue::String(name.into())]).unwrap()
}

#[test]
fn member_metadata_and_type_are_backed_by_the_declaration() {
    let value = member("value");
    assert_eq!(value.ast_node().unwrap().kind(), AstNodeKind::TypeMember);
    assert_eq!(
        support::text(&support::invoke(&value, "getName", &[]).unwrap()),
        "value"
    );
    assert_eq!(
        support::invoke(&value, "getType", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::TypeKeyword
    );
    assert_eq!(
        support::invoke(&value, "getAccessModifier", &[]).unwrap(),
        RuntimeValue::Int(0)
    );
    assert_eq!(
        support::property(&value, "isStatic").unwrap(),
        RuntimeValue::Bool(false)
    );
    assert_eq!(
        support::property(&value, "isReadonly").unwrap(),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        support::property(&value, "isOptional").unwrap(),
        RuntimeValue::Bool(false)
    );
    assert_eq!(
        support::property(&value, "isMethod").unwrap(),
        RuntimeValue::Bool(false)
    );
    assert_eq!(
        support::invoke(&value, "getDeclaration", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::ClassFieldDeclaration
    );
}

#[test]
fn member_flags_cover_static_optional_and_method_declarations() {
    let optional = member("optional");
    assert_eq!(
        support::invoke(&optional, "getAccessModifier", &[]).unwrap(),
        RuntimeValue::Int(1)
    );
    assert_eq!(
        support::property(&optional, "isOptional").unwrap(),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        support::property(&member("count"), "isStatic").unwrap(),
        RuntimeValue::Bool(true)
    );
    let method = member("call");
    assert_eq!(
        support::invoke(&method, "getAccessModifier", &[]).unwrap(),
        RuntimeValue::Int(2)
    );
    assert_eq!(
        support::property(&method, "isMethod").unwrap(),
        RuntimeValue::Bool(true)
    );
    assert_eq!(
        support::invoke(&method, "getType", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .kind(),
        AstNodeKind::TypeFunction
    );
}

#[test]
fn member_readonly_properties_missing_declarations_and_invalid_calls() {
    let value = member("value");
    support::assert_invalid(
        support::write(&value, "isStatic", RuntimeValue::Bool(true)),
        "Type.Member.isStatic",
    );
    support::assert_invalid(
        support::write(&value, "isReadonly", RuntimeValue::Bool(false)),
        "Type.Member.isReadonly",
    );
    support::assert_invalid(
        support::invoke(&value, "getName", &[RuntimeValue::Int(0)]),
        "Type.Member.getName",
    );
    support::assert_invalid(
        support::invoke(&value, "getType", &[RuntimeValue::Int(0)]),
        "Type.Member.getType",
    );
    let class = support::parameter_type(SOURCE, "box");
    assert_eq!(
        support::invoke(
            &class,
            "getMember",
            &[RuntimeValue::String("missing".into())]
        )
        .unwrap(),
        RuntimeValue::Undefined
    );
    assert!(matches!(
        support::property(&value, "getType"),
        Ok(RuntimeValue::BoundMethod { .. })
    ));
}
