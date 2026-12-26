//! Unicode-safe member-access receiver detection and resolution.

use tsp_diagnostics::SourceId;
use tsp_sema::ty::TypeId;
use tsp_sema::{ModuleId, SemanticModel};

use super::is_word_char;

/// Resolves the type of the receiver expression before a `.`.
///
/// A simple identifier receiver is resolved through the semantic model or the
/// module scope first so `Console.` and `Console.in|` both find namespace
/// members; complex expressions fall back to the model's expression types.
pub(super) fn receiver_type(
    model: &SemanticModel,
    module: ModuleId,
    source_id: SourceId,
    text: &str,
    expression_offset: u32,
) -> Option<TypeId> {
    // Prefer the semantic expression type at the receiver's span. That type
    // can be flow-narrowed (for example `x` inside `if (x instanceof C)`),
    // while the declared symbol type remains the broad union.
    let end = (expression_offset as usize).min(text.len());
    let inside = end.saturating_sub(1) as u32;
    if let Some(ty) = model.type_at(source_id, inside) {
        let symbol_kind = model
            .symbol_at(source_id, inside)
            .map(|symbol| model.symbols().symbol(symbol).kind);
        if ty != TypeId::UNKNOWN
            && ty != TypeId::ERROR
            && symbol_kind.is_some_and(|kind| {
                matches!(
                    kind,
                    tsp_sema::SymbolKind::Variable(_) | tsp_sema::SymbolKind::Parameter
                )
            })
        {
            return Some(ty);
        }
    }
    if let Some(ty) = receiver_symbol_type(model, module, source_id, text, expression_offset) {
        return Some(ty);
    }
    None
}

fn receiver_symbol_type(
    model: &SemanticModel,
    module: ModuleId,
    source_id: SourceId,
    text: &str,
    expression_offset: u32,
) -> Option<TypeId> {
    let end = (expression_offset as usize).min(text.len());
    if !text.is_char_boundary(end) {
        return None;
    }
    let before = text.get(..end)?;
    let (last_start, last) = before.char_indices().next_back()?;
    if !is_word_char(last) {
        return None;
    }
    let mut start = last_start;
    for (index, ch) in before.get(..last_start)?.char_indices().rev() {
        if !is_word_char(ch) {
            break;
        }
        start = index;
    }
    if before.get(..start)?.ends_with('.') {
        return None;
    }
    let word = text.get(start..end)?;
    let symbol = model.symbol_at(source_id, start as u32).or_else(|| {
        let scope = model.analysis().module_scopes.get(&module).copied()?;
        model
            .symbols()
            .lookup_value(scope, word)
            .or_else(|| model.symbols().lookup_type(scope, word))
    })?;
    model.type_of_symbol(symbol)
}

/// Returns the byte offset of the expression before a trailing `.` or `?.`,
/// allowing a partially typed member prefix after the dot.
pub(super) fn member_access_offset(text: &str, offset: u32) -> Option<u32> {
    let cursor = (offset as usize).min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let mut start = cursor;
    for (index, ch) in text.get(..cursor)?.char_indices().rev() {
        if !is_word_char(ch) {
            break;
        }
        start = index;
    }
    let trimmed = text.get(..start)?.trim_end_matches(char::is_whitespace);
    let before_dot = trimmed.strip_suffix('.')?;
    let before_dot = before_dot.trim_end_matches(char::is_whitespace);
    let before_dot = before_dot.strip_suffix('?').unwrap_or(before_dot);
    let (index, ch) = before_dot.char_indices().last()?;
    Some((index + ch.len_utf8()) as u32)
}
