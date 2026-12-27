//! `UnaryExpression`: prefix unary operators.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{unary_operator, ExpressionData};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "UnaryExpression.create";
    check_arity(OPERATION, args, 2, 2)?;
    let operator = unary_operator(OPERATION, &args[0])?;
    let expression = ExpressionChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::UnaryExpression,
        NodeState::Expression(ExpressionData::Unary {
            operator,
            expression,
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
        "getOperator" | "getExpression" => (0, 0),
        "setOperator" | "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Unary {
        operator,
        expression,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a unary expression"));
    };
    match member {
        "getOperator" => Ok(RuntimeValue::Int(*operator as i64)),
        "setOperator" => {
            *operator = unary_operator(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getExpression" => Ok(expression.value()),
        "setExpression" => {
            *expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
