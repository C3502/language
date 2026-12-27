//! `ConditionalExpression`: `condition ? then : else`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ConditionalExpression.create";
    check_arity(OPERATION, args, 3, 3)?;
    let condition = ExpressionChild::parse(OPERATION, &args[0])?;
    let then_expression = ExpressionChild::parse(OPERATION, &args[1])?;
    let else_expression = ExpressionChild::parse(OPERATION, &args[2])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ConditionalExpression,
        NodeState::Expression(ExpressionData::Conditional {
            condition,
            then_expression,
            else_expression,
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
        "getCondition" | "getThen" | "getElse" => (0, 0),
        "setCondition" | "setThen" | "setElse" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Conditional {
        condition,
        then_expression,
        else_expression,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a conditional expression"));
    };
    match member {
        "getCondition" => Ok(condition.value()),
        "setCondition" => {
            *condition = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getThen" => Ok(then_expression.value()),
        "setThen" => {
            *then_expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getElse" => Ok(else_expression.value()),
        "setElse" => {
            *else_expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
