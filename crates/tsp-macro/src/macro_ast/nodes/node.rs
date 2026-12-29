//! The three operations inherited by every syntax `Node`.

use super::super::{check_arity, AstNode, NodeOperations, RuntimeValue, ValueResult};
use super::source_position;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

pub(in crate::macro_ast) fn invoke_base(
    node: &AstNode,
    member: &str,
    args: &[RuntimeValue],
) -> Option<ValueResult> {
    if !matches!(member, "toString" | "clone" | "getSourcePosition") {
        return None;
    }
    let value = check_arity(&node.operation(member), args, 0, 0).map(|()| match member {
        "toString" => RuntimeValue::String(node.render()),
        "clone" => RuntimeValue::ast(node.clone_node()),
        "getSourcePosition" => node
            .position
            .as_ref()
            .map_or(RuntimeValue::Undefined, source_position::value),
        _ => unreachable!(),
    });
    Some(value)
}
