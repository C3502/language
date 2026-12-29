//! `TryStatement`: guarded block with catch clauses and optional finally block.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{catch_list, catch_list_value, optional_block, BlockChild, StatementData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TryStatement.create";
    check_arity(OPERATION, args, 1, 3)?;
    let body = BlockChild::parse(OPERATION, &args[0])?;
    let catches = catch_list(OPERATION, args.get(1))?;
    let finally_block = optional_block(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TryStatement,
        NodeState::Statement(StatementData::Try {
            body,
            catches,
            finally_block,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Statement(StatementData::Try { catches, .. }) = &node.state else {
        return Err(node.invalid(member, "not a try statement"));
    };
    match member {
        "catches" => Ok(catch_list_value(catches)),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getBody" | "getFinally" => (0, 0),
        "setBody" => (1, 1),
        "setFinally" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Try {
        body,
        finally_block,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a try statement"));
    };
    match member {
        "getBody" => Ok(body.value()),
        "setBody" => {
            *body = BlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getFinally" => Ok(finally_block
            .as_ref()
            .map_or(RuntimeValue::Undefined, BlockChild::value)),
        "setFinally" => {
            *finally_block = optional_block(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
