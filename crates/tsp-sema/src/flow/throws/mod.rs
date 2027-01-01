//! Optional `@Throws(...)` inference for implementation declarations.
//!
//! Declarations in `.tsp` files with a body and no `@Throws` annotation
//! aggregate the unhandled errors of their body. The aggregate is propagated
//! over the call graph to a fixed point without re-running type checking.
//!
//! The pass is split into focused modules:
//!
//! - [`collect`] finds every declaration and closure that may infer throws;
//! - [`infer`] applies inference rounds and rewrites recorded signatures;
//! - [`calls`] refreshes the throws of recorded calls after each round;
//! - [`overrides`] validates inferred throws against inherited contracts;
//! - [`impl_links`] validates `.d.tsp` declaration links against the
//!   implementation.

mod calls;
mod collect;
mod impl_links;
mod infer;
mod overrides;

use std::collections::HashSet;

use tsp_diagnostics::{DiagnosticBag, Span};

use crate::check::TypeCheckResult;
use crate::ty::TypeWorld;
use crate::NameAnalysis;

pub(crate) use calls::refresh_call_throws;
pub(crate) use collect::{collect_targets, ThrowsTargetInfo};
use impl_links::check_implementation_links;
pub(crate) use infer::{apply_round, body_contracts, inferred_throws};
use overrides::check_overrides;

/// Validates inferred/explicit throws after inference has updated effective
/// signatures: implementation links against `.d.tsp` contracts and overrides
/// against base/interface members.
pub(crate) fn check_contracts(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    targets: &[ThrowsTargetInfo],
    inferred_spans: &HashSet<Span>,
) -> DiagnosticBag {
    let mut diagnostics = DiagnosticBag::new();
    check_overrides(world, targets, inferred_spans, &mut diagnostics);
    check_implementation_links(analysis, world, checked, &mut diagnostics);
    diagnostics
}
