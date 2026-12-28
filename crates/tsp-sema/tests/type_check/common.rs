//! Shared helpers for the bidirectional type-checking tests.
//!
//! Capability-specific modules import these helpers through `super::common`.

pub(crate) use std::path::Path;

pub(crate) use tsp_diagnostics::render_all;
pub(crate) use tsp_sema::ty::{LiteralTypeValue, Type, TypeId};
pub(crate) use tsp_sema::{check_disk_file, check_file, ResolvedCall, SymbolId, TypeCheckOutput};

pub(crate) fn render_output(output: &TypeCheckOutput) -> String {
    let diagnostics = output.all_diagnostics();
    render_all(&diagnostics, &output.analysis.sources)
}

pub(crate) fn check_clean(source: &str) -> TypeCheckOutput {
    let output = check_file("/entry.tsp", source);
    assert!(
        !output.has_errors(),
        "expected a clean type check, got:\n{}",
        render_output(&output)
    );
    output
}

pub(crate) fn check_with_error(source: &str, code: &str) -> TypeCheckOutput {
    let output = check_file("/entry.tsp", source);
    assert!(
        output.has_errors(),
        "expected diagnostic `{code}`, but the check was clean"
    );
    assert!(
        output
            .all_diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some(code)),
        "expected diagnostic `{code}`, got:\n{}",
        render_output(&output)
    );
    output
}

pub(crate) fn entry_symbol(output: &TypeCheckOutput, name: &str) -> SymbolId {
    output
        .analysis
        .symbols
        .iter_symbols()
        .find(|symbol| symbol.module == output.analysis.modules.entry && symbol.name == name)
        .unwrap_or_else(|| panic!("no entry symbol named `{name}`"))
        .id
}

pub(crate) fn binding_type(output: &TypeCheckOutput, name: &str) -> TypeId {
    let symbol = entry_symbol(output, name);
    *output
        .checked
        .binding_types
        .get(&symbol)
        .unwrap_or_else(|| panic!("binding `{name}` has no recorded type"))
}

pub(crate) fn nominal_symbol(output: &TypeCheckOutput, ty: TypeId) -> Option<SymbolId> {
    match output.world.arena.get(ty) {
        Type::Nominal { symbol, .. } => Some(*symbol),
        _ => None,
    }
}

pub(crate) fn assert_nominal_type(
    output: &TypeCheckOutput,
    binding: &str,
    expected: Option<SymbolId>,
) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    assert_eq!(
        nominal_symbol(output, ty),
        expected,
        "binding `{binding}` has type `{display}`, expected `{expected:?}`"
    );
}

pub(crate) fn assert_literal_int(output: &TypeCheckOutput, binding: &str, expected: i64) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::Int(value)) => assert_eq!(*value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected}"
        ),
    }
}

pub(crate) fn assert_literal_string(output: &TypeCheckOutput, binding: &str, expected: &str) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::String(value)) => assert_eq!(value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected:?}"
        ),
    }
}

pub(crate) fn assert_literal_bool(output: &TypeCheckOutput, binding: &str, expected: bool) {
    let ty = binding_type(output, binding);
    let display = output.world.arena.display(ty, &output.analysis.symbols);
    match output.world.arena.get(ty) {
        Type::Literal(LiteralTypeValue::Bool(value)) => assert_eq!(*value, expected),
        other => panic!(
            "binding `{binding}` has type `{display}` ({other:?}), expected literal {expected:?}"
        ),
    }
}

pub(crate) fn std_module_symbol(output: &TypeCheckOutput, specifier: &str, name: &str) -> SymbolId {
    let module = output
        .analysis
        .modules
        .iter()
        .find(|module| module.specifier == specifier)
        .unwrap_or_else(|| panic!("module `{specifier}` is not loaded"))
        .id;
    let target = output
        .analysis
        .symbols
        .module_exports(module)
        .and_then(|exports| exports.named.get(name))
        .unwrap_or_else(|| panic!("`{specifier}` does not export `{name}`"));
    target
        .ty
        .or(target.value)
        .unwrap_or_else(|| panic!("export `{name}` has no symbol"))
}

pub(crate) fn resolved_call_contains(output: &TypeCheckOutput, expected: &ResolvedCall) -> bool {
    output
        .checked
        .resolved_calls
        .values()
        .any(|call| call == expected)
}

pub(crate) fn resolved_call_count(output: &TypeCheckOutput, expected: &ResolvedCall) -> usize {
    output
        .checked
        .resolved_calls
        .values()
        .filter(|call| *call == expected)
        .count()
}
