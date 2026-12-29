//! Shared execution helper for semantic subtype contract tests.

use std::sync::Arc;

use tsp_macro::macro_ast::{semantic_type_value, AstError};
use tsp_macro::RuntimeValue;
use tsp_sema::{SemanticModel, SymbolKind};

pub fn parameter_type(source: &str, name: &str) -> RuntimeValue {
    parameter_views(source, Some(name))
        .pop()
        .expect("parameter view")
}

pub fn parameter_types(source: &str) -> Vec<RuntimeValue> {
    parameter_views(source, None)
}

fn parameter_views(source: &str, named: Option<&str>) -> Vec<RuntimeValue> {
    let model = Arc::new(SemanticModel::analyze_file("/semantic-view.tsp", source));
    assert!(!model.has_errors(), "{:#?}", model.diagnostics());
    let types = model
        .symbols()
        .iter_symbols()
        .filter(|symbol| symbol.kind == SymbolKind::Parameter)
        .filter(|symbol| named.is_none_or(|name| symbol.name == name))
        .filter_map(|symbol| model.type_of_symbol(symbol.id))
        .collect::<Vec<_>>();
    assert!(!types.is_empty(), "requested parameter not found");
    types
        .into_iter()
        .map(|ty| semantic_type_value(model.clone(), model.modules().entry, ty))
        .collect()
}

pub fn symbol_type(source: &str, name: &str) -> RuntimeValue {
    let model = Arc::new(SemanticModel::analyze_file("/semantic-view.tsp", source));
    assert!(!model.has_errors(), "{:#?}", model.diagnostics());
    let symbol = model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.name == name && symbol.kind != SymbolKind::Parameter)
        .unwrap_or_else(|| panic!("symbol {name} not found"));
    let ty = model.type_of_symbol(symbol.id).expect("symbol type");
    semantic_type_value(model.clone(), model.modules().entry, ty)
}

pub fn property(value: &RuntimeValue, name: &str) -> Result<RuntimeValue, AstError> {
    value.ast_handle().unwrap().borrow().get_member(value, name)
}

pub fn invoke(
    value: &RuntimeValue,
    name: &str,
    args: &[RuntimeValue],
) -> Result<RuntimeValue, AstError> {
    value
        .ast_handle()
        .unwrap()
        .borrow_mut()
        .call(value, name, args)
}

pub fn write(value: &RuntimeValue, name: &str, next: RuntimeValue) -> Result<(), AstError> {
    value
        .ast_handle()
        .unwrap()
        .borrow_mut()
        .set_member(name, next)
}

pub fn element_types(value: &RuntimeValue) -> Vec<RuntimeValue> {
    value
        .as_sequence()
        .expect("array")
        .borrow()
        .iter()
        .cloned()
        .collect()
}

pub fn text(value: &RuntimeValue) -> &str {
    match value {
        RuntimeValue::String(value) => value,
        other => panic!("expected String, got {other:?}"),
    }
}

pub fn assert_type_methods(value: &RuntimeValue) {
    let rendered = invoke(value, "toString", &[]).unwrap();
    assert!(!text(&rendered).is_empty());
    let copy = RuntimeValue::ast(value.ast_node().unwrap());
    assert_eq!(
        invoke(value, "equals", std::slice::from_ref(&copy)).unwrap(),
        RuntimeValue::Bool(true)
    );
    assert!(matches!(
        invoke(value, "compareTo", std::slice::from_ref(&copy)).unwrap(),
        RuntimeValue::Enum { variant: 1, .. }
    ));
}

pub fn assert_invalid(result: Result<impl std::fmt::Debug, AstError>, operation: &str) {
    assert!(
        matches!(
            result,
            Err(AstError::InvalidAstOperation { operation: ref actual, .. })
                if actual == operation
        ),
        "expected invalid {operation}, got {result:?}"
    );
}
