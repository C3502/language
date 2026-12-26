//! Lookup-table construction for [`Classifier`](super::Classifier).
//!
//! The classifier resolves several token classes through precomputed
//! name-to-symbol tables: macro-expanded bindings and annotation-like symbols
//! visible in the current module.

use super::*;

pub(super) fn build_expanded_table<'a>(
    expanded: Option<&'a ExpandedModel>,
    path: &str,
) -> HashMap<&'a str, SymbolId> {
    let Some(expanded) = expanded else {
        return HashMap::new();
    };
    let Some(module) = expanded
        .model
        .modules()
        .iter()
        .find(|module| module.path == path)
    else {
        return HashMap::new();
    };
    let Some(scope_id) = expanded
        .model
        .analysis()
        .module_scopes
        .get(&module.id)
        .copied()
    else {
        return HashMap::new();
    };
    let scope = expanded.model.symbols().scope(scope_id);
    let mut table = HashMap::new();
    for (name, &symbol) in &scope.type_bindings {
        table.insert(name.as_str(), symbol);
    }
    for (name, &symbol) in &scope.value_bindings {
        table.insert(name.as_str(), symbol);
    }
    table
}

pub(super) fn build_annotation_table(
    model: &SemanticModel,
    module_id: ModuleId,
) -> HashMap<&str, SymbolId> {
    let mut table = HashMap::new();
    for symbol_id in model.visible_symbols_in_module(module_id) {
        let symbol = model.symbols().symbol(symbol_id);
        if macro_symbols::is_annotation_kind(symbol.kind) {
            table.entry(symbol.name.as_str()).or_insert(symbol.id);
        }
    }
    table
}
