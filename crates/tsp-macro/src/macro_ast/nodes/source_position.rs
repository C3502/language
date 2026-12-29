//! Foundation `SourcePosition`: byte offsets and one-based line/column.

use tsp_diagnostics::{LineCol, SourceFile, Span};

use super::super::core::{HostState, NodeState};
use super::super::{check_arity, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct SourcePositionData {
    pub(in crate::macro_ast) span: Span,
    line: u32,
    column: u32,
}

impl SourcePositionData {
    pub(in crate::macro_ast) fn new(span: Span, source: &SourceFile) -> Self {
        let LineCol { line, column } = source.line_col(span.start);
        Self { span, line, column }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn value(position: &SourcePositionData) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        AstNodeKind::SourcePosition,
        NodeState::Host(HostState::SourcePosition(position.clone())),
    ))
}

fn invoke(
    node: &mut AstNode,
    _receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    check_arity(&node.operation(member), args, 0, 0)?;
    let NodeState::Host(HostState::SourcePosition(position)) = &node.state else {
        return Err(node.invalid(member, "not a source position"));
    };
    let number = match member {
        "getStart" => position.span.start,
        "getEnd" => position.span.end,
        "getLine" => position.line,
        "getColumn" => position.column,
        _ => return Err(node.unsupported(member)),
    };
    Ok(RuntimeValue::Int(i64::from(number)))
}
