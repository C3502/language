//! Contract coverage for `Type.Tuple`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
function target(value: [Int, String], readonly_value: readonly [Boolean]): Int { return 0 }
"#;

#[test]
fn tuple_readonly_flag_and_element_types_are_live() {
    let tuple = support::parameter_type(SOURCE, "value");
    assert_eq!(tuple.ast_node().unwrap().kind(), AstNodeKind::TypeTuple);
    support::assert_type_methods(&tuple);
    assert_eq!(
        support::property(&tuple, "isReadonly").unwrap(),
        RuntimeValue::Bool(false)
    );
    let elements = support::element_types(&support::property(&tuple, "elements").unwrap());
    assert_eq!(elements.len(), 2);
    assert_eq!(
        support::text(&support::invoke(&elements[0], "getName", &[]).unwrap()),
        "Int"
    );
    assert_eq!(
        support::text(&support::invoke(&elements[1], "getName", &[]).unwrap()),
        "String"
    );
    let readonly = support::parameter_type(SOURCE, "readonly_value");
    assert_eq!(
        support::property(&readonly, "isReadonly").unwrap(),
        RuntimeValue::Bool(true)
    );
}

#[test]
fn tuple_readonly_properties_reject_writes_and_bad_arguments() {
    let tuple = support::parameter_type(SOURCE, "value");
    support::assert_invalid(
        support::write(&tuple, "isReadonly", RuntimeValue::Bool(true)),
        "Type.Tuple.isReadonly",
    );
    support::assert_invalid(
        support::write(&tuple, "elements", RuntimeValue::array(Vec::new())),
        "Type.Tuple.elements",
    );
    support::assert_invalid(
        support::invoke(&tuple, "toString", &[RuntimeValue::Int(0)]),
        "Type.Tuple.toString",
    );
    assert!(matches!(
        support::property(&tuple, "members"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
