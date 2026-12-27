//! Quoted syntax has source and provenance in Wave 1, not structured body slots.

use super::super::core::NodeState;
use super::super::{AstNode, AstNodeKind, NodeOperations, RenderedText, RuntimeValue};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

pub(crate) fn fragment(rendered: RenderedText) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        AstNodeKind::QuoteExpression,
        NodeState::Quote(rendered),
    ))
}
