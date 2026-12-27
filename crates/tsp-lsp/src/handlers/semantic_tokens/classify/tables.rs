//! Annotation-like symbols visible in the current module.

use super::*;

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
