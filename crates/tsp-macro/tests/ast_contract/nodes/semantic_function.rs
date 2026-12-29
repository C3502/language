//! Contract coverage for `Type.Function`.

use crate::semantic_support as support;
use tsp_macro::macro_ast::AstNodeKind;
use tsp_macro::RuntimeValue;

const SOURCE: &str = r#"
async function target(left: Int, right: String): Boolean { return true }
"#;

#[test]
fn function_async_parameters_and_return_type_are_live() {
    let function = support::symbol_type(SOURCE, "target");
    assert_eq!(
        function.ast_node().unwrap().kind(),
        AstNodeKind::TypeFunction
    );
    support::assert_type_methods(&function);
    assert_eq!(
        support::property(&function, "isAsync").unwrap(),
        RuntimeValue::Bool(true)
    );
    let parameters = support::element_types(&support::property(&function, "parameters").unwrap());
    assert_eq!(parameters.len(), 2);
    assert_eq!(
        support::text(&support::invoke(&parameters[0], "getName", &[]).unwrap()),
        "Int"
    );
    let returned = support::invoke(&function, "getReturnType", &[]).unwrap();
    assert!(
        support::text(&support::invoke(&returned, "toString", &[]).unwrap()).contains("Boolean")
    );
}

#[test]
fn function_properties_are_readonly_and_invalid_calls_trap() {
    let function = support::symbol_type(SOURCE, "target");
    support::assert_invalid(
        support::write(&function, "isAsync", RuntimeValue::Bool(false)),
        "Type.Function.isAsync",
    );
    support::assert_invalid(
        support::write(&function, "parameters", RuntimeValue::array(Vec::new())),
        "Type.Function.parameters",
    );
    support::assert_invalid(
        support::invoke(&function, "getReturnType", &[RuntimeValue::Int(0)]),
        "Type.Function.getReturnType",
    );
    assert!(matches!(
        support::property(&function, "getName"),
        Err(tsp_macro::macro_ast::AstError::UndeclaredMember { .. })
    ));
}
