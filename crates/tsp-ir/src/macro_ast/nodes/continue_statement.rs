//! `ContinueStatement`: an optional labelled loop continue.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{optional_identifier, StatementData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ContinueStatement.create";
    check_arity(OPERATION, args, 0, 1)?;
    let label = optional_identifier(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ContinueStatement,
        NodeState::Statement(StatementData::Continue { label }),
    )))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getLabel" => (0, 0),
        "setLabel" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Continue { label }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a continue statement"));
    };
    match member {
        "getLabel" => Ok(label
            .as_ref()
            .map_or(RuntimeValue::Undefined, |label| label.value())),
        "setLabel" => {
            *label = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
