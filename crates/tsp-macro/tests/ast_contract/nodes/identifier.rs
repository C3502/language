//! Contract coverage for `Identifier`.

use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::RuntimeValue;

#[test]
fn create_get_set_clone_and_render() {
    let mut factory = AstFactoryContext::default();
    let name = RuntimeValue::String("original".into());
    let id = factory
        .create("Identifier", std::slice::from_ref(&name))
        .unwrap();
    assert_eq!(id.ast_node().unwrap().kind(), AstNodeKind::Identifier);
    assert_eq!(crate::call_node(&id, "getName", &[]), Ok(name.clone()));
    assert_eq!(
        crate::call_node(&id, "getSourcePosition", &[]),
        Ok(RuntimeValue::Undefined)
    );

    let copy = crate::call_node(&id, "clone", &[]).unwrap();
    let renamed = RuntimeValue::String("renamed".into());
    let fluent = crate::call_node(&id, "setName", std::slice::from_ref(&renamed)).unwrap();
    assert_eq!(fluent, id);
    assert_eq!(crate::call_node(&id, "getName", &[]), Ok(renamed.clone()));
    assert_eq!(crate::call_node(&fluent, "toString", &[]), Ok(renamed));
    assert_eq!(crate::call_node(&copy, "toString", &[]), Ok(name));
}

#[test]
fn unique_names_differ_and_invalid_arguments_trap() {
    let mut factory = AstFactoryContext::default();
    let stem = RuntimeValue::String("same".into());
    let args = [stem.clone(), RuntimeValue::Bool(true)];
    let first = factory.create("Identifier", &args).unwrap();
    let second = factory.create("Identifier", &args).unwrap();
    let first_name = first.ast_node().unwrap().render();
    let second_name = second.ast_node().unwrap().render();
    assert!(first_name.starts_with("same") && second_name.starts_with("same"));
    assert_ne!(first_name, second_name);
    assert_eq!(
        factory
            .create("Identifier", &[stem, RuntimeValue::Bool(false)])
            .unwrap()
            .ast_node()
            .unwrap()
            .render(),
        "same"
    );
    for result in [
        factory.create("Identifier", &[]),
        factory.create("Identifier", &[RuntimeValue::Int(1)]),
        factory.create(
            "Identifier",
            &[RuntimeValue::String("x".into()), RuntimeValue::Int(1)],
        ),
    ] {
        assert!(matches!(
            result,
            Err(AstError::InvalidAstOperation { operation, .. }) if operation == "Identifier.create"
        ));
    }
    assert!(matches!(
        crate::call_node(&first, "setName", &[RuntimeValue::Int(1)]),
        Err(AstError::InvalidAstOperation { operation, .. }) if operation == "Identifier.setName"
    ));
}
