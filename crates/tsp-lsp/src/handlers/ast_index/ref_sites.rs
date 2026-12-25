//! Recording of identifier reference sites during the syntax walk.
//!
//! Each recorded [`RefSite`] pairs the identifier span with the syntax node id
//! used by the semantic model's `value_refs` and `type_refs` maps, so the
//! references and rename handlers can translate resolved symbols back into
//! source locations.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{NodeId, QualifiedName};

use super::walker::Walker;
use super::RefSite;

impl Walker<'_> {
    pub(super) fn record_ref(&mut self, node: NodeId, span: Span) {
        if !span.is_empty() {
            self.ref_sites.push(RefSite { node, span });
        }
    }

    pub(super) fn record_qualified_ref(&mut self, node: NodeId, name: &QualifiedName) {
        let span = name.parts.last().map(|part| part.span).unwrap_or(name.span);
        self.record_ref(node, span);
    }
}
