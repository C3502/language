//! Binding-pattern and type-alias declaration helpers shared by passes.
//!
//! Pass 1 uses these for module-level declarations; Pass 2 reuses them for
//! parameters and block-scoped bindings. Every declared name is recorded in
//! `span_refs` so position queries can find the exact name token.

use std::collections::HashMap;

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::{BindingPattern, Ident, NodeId};

use crate::module_graph::ModuleId;
use crate::symbol::{
    declare_in_scope, duplicate_declaration, DeclareSpec, ScopeId, Slots, SymbolId, SymbolKind,
    SymbolTable,
};

/// Context shared by every binding introduced through a binding pattern.
#[derive(Copy, Clone)]
pub(crate) struct BindingDecl {
    pub module: ModuleId,
    pub kind: SymbolKind,
    pub decl_node: Option<NodeId>,
    pub is_exported: bool,
}

/// Declares a `type Name = ...` alias in `scope`.
pub(crate) fn declare_type_alias(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    span_refs: &mut HashMap<Span, SymbolId>,
    module: ModuleId,
    scope: ScopeId,
    name: &Ident,
) -> SymbolId {
    let spec = DeclareSpec {
        scope,
        name,
        kind: SymbolKind::TypeAlias,
        slots: Slots::Type,
        decl_node: None,
        is_exported: false,
    };
    let symbol = declare_in_scope(symbols, diagnostics, module, spec);
    if !name.name.is_empty() {
        span_refs.insert(name.span, symbol);
    }
    symbol
}

/// Declares all names bound by `pattern` in `scope`.
pub(crate) fn declare_binding_pattern(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    span_refs: &mut HashMap<Span, SymbolId>,
    scope: ScopeId,
    pattern: &BindingPattern,
    decl: BindingDecl,
) -> Vec<(String, SymbolId, Span)> {
    let mut bindings = Vec::new();
    declare_pattern_into(
        symbols,
        diagnostics,
        span_refs,
        scope,
        pattern,
        decl,
        &mut bindings,
    );
    bindings
}

fn declare_pattern_into(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    span_refs: &mut HashMap<Span, SymbolId>,
    scope: ScopeId,
    pattern: &BindingPattern,
    decl: BindingDecl,
    bindings: &mut Vec<(String, SymbolId, Span)>,
) {
    match pattern {
        BindingPattern::Ident { name, span, .. } => {
            if name.name.is_empty() {
                return;
            }
            if let Some(existing) = symbols.lookup_value_in_scope(scope, &name.name) {
                let previous_span = symbols.symbol(existing).decl_span;
                duplicate_declaration(diagnostics, &name.name, name.span, previous_span);
                return;
            }
            let symbol = symbols.add_symbol(
                name.name.clone(),
                decl.kind,
                decl.module,
                name.span,
                decl.decl_node,
                decl.is_exported,
            );
            symbols.bind_value(scope, name.name.clone(), symbol);
            span_refs.insert(name.span, symbol);
            bindings.push((name.name.clone(), symbol, *span));
        }
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                declare_pattern_into(
                    symbols,
                    diagnostics,
                    span_refs,
                    scope,
                    element,
                    decl,
                    bindings,
                );
            }
            if let Some(rest) = rest {
                declare_pattern_into(symbols, diagnostics, span_refs, scope, rest, decl, bindings);
            }
        }
    }
}
