//! `ParenthesizedType`: an explicitly grouped type.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{TypeChild, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ParenthesizedType.create";
    check_arity(OPERATION, args, 1, 1)?;
    let type_node = TypeChild::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ParenthesizedType,
        NodeState::TypeNode(TypeNodeData::Parenthesized { type_node }),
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
        "getType" => (0, 0),
        "setType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Parenthesized { type_node }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a parenthesized type"));
    };
    match member {
        "getType" => Ok(type_node.value()),
        "setType" => {
            *type_node = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
