//! `InstanceOfExpression`: `expression instanceof TypeNode`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::type_node::{ExpressionChild, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "InstanceOfExpression.create";
    check_arity(OPERATION, args, 2, 2)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    let type_node = TypeChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InstanceOfExpression,
        NodeState::Expression(ExpressionData::InstanceOf {
            expression,
            type_node,
        }),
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
        "getExpression" | "getType" => (0, 0),
        "setExpression" | "setType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::InstanceOf {
        expression,
        type_node,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an instanceof expression"));
    };
    match member {
        "getExpression" => Ok(expression.value()),
        "setExpression" => {
            *expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getType" => Ok(type_node.value()),
        "setType" => {
            *type_node = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
