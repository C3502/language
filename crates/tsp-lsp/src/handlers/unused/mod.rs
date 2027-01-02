//! Unused-symbol hints and canonical source-level candidates.
//!
//! Every candidate is checked against exact resolved symbol identities.  The
//! analysis consumes the current module's semantic facts and cached syntax
//! indexes only; no neighboring module is parsed or scanned.

mod collect;
mod decls;
mod exemptions;
mod exports;
mod imports;
mod members;

use serde_json::{json, Value};
use tsp_diagnostics::Span;
use tsp_sema::{SemanticModel, SymbolId};

use crate::position::LineIndex;

pub(crate) use collect::{collect_unused_hints, collect_unused_hints_for_workspace};

/// One canonical unused-symbol finding in raw-source coordinates.
#[derive(Clone, Debug)]
pub(crate) struct UnusedHint {
    pub(crate) code: &'static str,
    pub(crate) name: String,
    pub(crate) name_span: Span,
    pub(crate) message: String,
}

impl UnusedHint {
    /// Converts this finding to the LSP diagnostic representation.
    pub(crate) fn to_lsp(&self, line_index: &LineIndex, text: &str) -> Value {
        json!({
            "range": line_index.span_range(text, self.name_span).to_json(),
            "severity": 4,
            "tags": [1],
            "source": "tsp",
            "code": self.code,
            "message": self.message,
        })
    }
}

const CATEGORY_MEMBER_FIELD: u8 = 5;
const CATEGORY_MEMBER_METHOD: u8 = 6;
const CATEGORY_MEMBER_GETTER: u8 = 7;
const CATEGORY_MEMBER_SETTER: u8 = 8;

type GroupKey = (SymbolId, u8);

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct SpanKey {
    path: String,
    start: u32,
    end: u32,
}

#[derive(Clone)]
struct Candidate {
    code: &'static str,
    name: String,
    name_span: Span,
    message: String,
    full_span: Span,
    symbol: SymbolId,
    target: SpanKey,
    group: Option<GroupKey>,
    self_filter: bool,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Usage {
    span: Span,
    symbol: Option<SymbolId>,
    target: Option<SpanKey>,
    token: String,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct ExpandedUsage {
    raw_span: Span,
    target: SpanKey,
    token: String,
}

#[derive(Clone, Debug)]
struct ExpandedMemberUsage {
    raw_span: Span,
    target: Option<SpanKey>,
    token: String,
}

#[derive(Default)]
struct ExpandedFacts {
    symbols: Vec<ExpandedUsage>,
    members: Vec<ExpandedMemberUsage>,
}

fn raw_symbol_target(model: &SemanticModel, symbol: SymbolId) -> Option<SpanKey> {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    Some(SpanKey {
        path: module.path.clone(),
        start: info.decl_span.start,
        end: info.decl_span.end,
    })
}

fn symbol_is_exported(model: &SemanticModel, span: Span) -> bool {
    model
        .symbol_at_exact_span(span)
        .is_some_and(|symbol| model.symbols().symbol(symbol).is_exported)
}

fn is_underscore_name(name: &str) -> bool {
    name == "_" || name.starts_with('_')
}

fn contains_self(span: &Span, self_spans: &[Span]) -> bool {
    self_spans.iter().any(|full| span_within(*span, *full))
}

fn span_within(inner: Span, outer: Span) -> bool {
    inner.source == outer.source && inner.start >= outer.start && inner.end <= outer.end
}

fn is_in_inactive(span: Span, regions: &[tsp_sema::InactiveRegion]) -> bool {
    regions.iter().any(|region| span_within(span, region.span))
}
