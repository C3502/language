//! `AssignmentExpression`: direct and compound assignment.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{assignment_operator, ExpressionData};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "AssignmentExpression.create";
    check_arity(OPERATION, args, 3, 3)?;
    let target = ExpressionChild::parse(OPERATION, &args[0])?;
    let operator = assignment_operator(OPERATION, &args[1])?;
    let value = ExpressionChild::parse(OPERATION, &args[2])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::AssignmentExpression,
        NodeState::Expression(ExpressionData::Assignment {
            target,
            operator,
            value,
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
        "getTarget" | "getOperator" | "getValue" => (0, 0),
        "setTarget" | "setOperator" | "setValue" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Assignment {
        target,
        operator,
        value,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an assignment expression"));
    };
    match member {
        "getTarget" => Ok(target.value()),
        "setTarget" => {
            *target = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getOperator" => Ok(RuntimeValue::Int(*operator as i64)),
        "setOperator" => {
            *operator = assignment_operator(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getValue" => Ok(value.value()),
        "setValue" => {
            *value = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
