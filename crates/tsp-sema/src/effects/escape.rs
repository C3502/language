//! Escape checks for `@Provide using` and `@Provide await using` bindings.
//!
//! The checker deliberately tracks lexical origins rather than value shapes.
//! A scoped binding is represented by its declaration symbol; every escape
//! site reports the declaration it would outlive.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};

use crate::symbol::SymbolId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedBinding {
    pub symbol: SymbolId,
    pub declaration: Span,
    pub depth: usize,
}

#[derive(Default)]
pub(crate) struct ScopedTracker {
    bindings: HashMap<SymbolId, ScopedBinding>,
    reported: HashSet<(SymbolId, Span)>,
    diagnostics: DiagnosticBag,
}

impl ScopedTracker {
    pub(crate) fn record(&mut self, symbol: SymbolId, declaration: Span, depth: usize) {
        self.bindings.insert(
            symbol,
            ScopedBinding {
                symbol,
                declaration,
                depth,
            },
        );
    }

    pub(crate) fn get(&self, symbol: SymbolId) -> Option<&ScopedBinding> {
        self.bindings.get(&symbol)
    }

    pub(crate) fn escape(
        &mut self,
        binding: &ScopedBinding,
        span: Span,
        message: &str,
        hint: Option<&str>,
    ) {
        if !self.reported.insert((binding.symbol, span)) {
            return;
        }
        let mut diagnostic = Diagnostic::error(message.to_owned())
            .with_code("E4073")
            .with_primary(span, "scoped capability binding escapes its lexical block");
        if let Some(hint) = hint {
            diagnostic = diagnostic.with_secondary(binding.declaration, hint.to_owned());
        }
        self.diagnostics.push(diagnostic);
    }

    pub(crate) fn finish(self) -> DiagnosticBag {
        self.diagnostics
    }
}
