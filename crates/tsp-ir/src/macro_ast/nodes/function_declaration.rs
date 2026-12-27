//! `FunctionDeclaration`: source-backed optional identifier access and mutation.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let max = match member {
        "getIdentifier" => 0,
        "setIdentifier" => 1,
        _ => return Err(node.unsupported(member)),
    };
    let operation = node.operation(member);
    check_arity(&operation, args, 0, max)?;
    let NodeState::FunctionDeclaration(slot) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a bridged function declaration",
        ));
    };
    if member == "getIdentifier" {
        return Ok(slot
            .value
            .clone()
            .map_or(RuntimeValue::Undefined, RuntimeValue::from_ast_handle));
    }
    slot.value =
        match args.first() {
            None | Some(RuntimeValue::Undefined) => None,
            Some(value) => {
                let identifier = value.ast_handle().filter(|handle| {
                    handle
                        .try_borrow()
                        .is_ok_and(|node| node.kind() == AstNodeKind::Identifier)
                });
                Some(identifier.ok_or_else(|| {
                    AstError::invalid(operation, "expected Identifier or undefined")
                })?)
            }
        };
    Ok(receiver.clone())
}
