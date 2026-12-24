//! Match-expression exhaustiveness and reachability checking.
//!
//! Entry point for the match sub-pass over one user module. It delegates AST
//! traversal to [`walk`], which hands each match expression to [`coverage`]
//! for domain computation and arm coverage, while [`or_bindings`] validates
//! that or-pattern alternatives bind identical names.
//!
//! The pass reports non-exhaustive matches with the missing variants or types,
//! unreachable arms after an unguarded catch-all or full coverage, and
//! mismatched or-pattern bindings. Guarded arms (`if cond`) never contribute
//! coverage.

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::SourceFile;

use super::FlowContext;

mod coverage;
mod or_bindings;
mod types;
mod walk;

/// Runs match checking over one user module.
pub(crate) fn check_module(
    context: &FlowContext<'_>,
    file: &SourceFile,
    diagnostics: &mut DiagnosticBag,
) {
    walk::visit_module_items(context, &file.items, diagnostics);
}
