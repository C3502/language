//! Contract coverage for `Type.Class`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
interface Named { getName(): String }
class Base<T> { public inherited?: T; public read(): String { return "base" } }
class Box<T> extends Base<T> implements Named {
  public value?: T
  private hidden?: Boolean
  public getName(): String { return "box" }
}
function target(left: Box<Int>, right: Box<Int>): Box<Int> { return left }
"#;

fn class() -> RuntimeValue {
    support::parameter_type(SOURCE, "left")
}

#[test]
fn class_declaration_arguments_bases_and_members_are_backed() {
    let class = class();
    assert_eq!(class.ast_node().unwrap().kind(), AstNodeKind::TypeClass);
    let declaration = support::invoke(&class, "getDeclaration", &[]).unwrap();
    assert_eq!(
        declaration.ast_node().unwrap().kind(),
        AstNodeKind::ClassDeclaration
    );
    let args = support::element_types(&support::property(&class, "typeArguments").unwrap());
    assert_eq!(args.len(), 1);
    assert_eq!(
        support::text(&support::invoke(&args[0], "getName", &[]).unwrap()),
        "Int"
    );
    let base = support::invoke(&class, "getBaseType", &[]).unwrap();
    assert_eq!(base.ast_node().unwrap().kind(), AstNodeKind::TypeClass);
    let interfaces =
        support::element_types(&support::invoke(&class, "getInterfaces", &[]).unwrap());
    assert_eq!(interfaces.len(), 1);
    assert_eq!(
        interfaces[0].ast_node().unwrap().kind(),
        AstNodeKind::TypeInterface
    );
    let members = support::element_types(&support::invoke(&class, "getMembers", &[]).unwrap());
    let names = members
        .iter()
        .map(|member| support::text(&support::invoke(member, "getName", &[]).unwrap()).to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, ["getName", "hidden", "inherited", "read", "value"]);
}

#[test]
fn class_lookup_optionality_readonly_and_invalid_inputs() {
    let mut views = support::parameter_types(SOURCE);
    let class = views.remove(0);
    let same = views.remove(0);
    support::assert_type_methods(&class);
    assert_eq!(
        support::invoke(&class, "equals", &[same]).unwrap(),
        RuntimeValue::Bool(true)
    );
    assert!(support::text(&support::invoke(&class, "toString", &[]).unwrap()).contains("Box"));
    let member =
        support::invoke(&class, "getMember", &[RuntimeValue::String("value".into())]).unwrap();
    assert_eq!(
        support::text(&support::invoke(&member, "getName", &[]).unwrap()),
        "value"
    );
    assert_eq!(
        support::invoke(
            &class,
            "getMember",
            &[RuntimeValue::String("missing".into())]
        )
        .unwrap(),
        RuntimeValue::Undefined
    );
    support::assert_invalid(
        support::write(&class, "typeArguments", RuntimeValue::array(Vec::new())),
        "Type.Class.typeArguments",
    );
    support::assert_invalid(
        support::invoke(&class, "getMember", &[RuntimeValue::Int(1)]),
        "Type.Class.getMember",
    );
    support::assert_invalid(
        support::invoke(&class, "getMembers", &[RuntimeValue::Int(1)]),
        "Type.Class.getMembers",
    );
}

#[test]
fn class_without_base_reports_an_honest_absent_optional() {
    let class = support::parameter_type(
        "class Plain {}\nfunction target(value: Plain): Int { return 0 }",
        "value",
    );
    assert_eq!(
        support::invoke(&class, "getBaseType", &[]).unwrap(),
        RuntimeValue::Undefined
    );
    assert!(
        support::element_types(&support::invoke(&class, "getInterfaces", &[]).unwrap()).is_empty()
    );
}
