//! `UpdateExpression`: prefix or postfix `++` / `--`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{update_operator, ExpressionData};
use super::type_node::{optional_bool, required_bool, ExpressionChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "UpdateExpression.create";
    check_arity(OPERATION, args, 2, 3)?;
    let operator = update_operator(OPERATION, &args[0])?;
    let expression = ExpressionChild::parse(OPERATION, &args[1])?;
    let is_prefix = optional_bool(OPERATION, "isPrefix", args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::UpdateExpression,
        NodeState::Expression(ExpressionData::Update {
            operator,
            expression,
            is_prefix,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::Update { is_prefix, .. }) = &node.state else {
        return Err(node.invalid(member, "not an update expression"));
    };
    match member {
        "isPrefix" => Ok(RuntimeValue::Bool(*is_prefix)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::Update { is_prefix, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an update expression"));
    };
    match member {
        "isPrefix" => {
            *is_prefix = required_bool(&operation, "isPrefix", &value)?;
            Ok(())
        }
        _ => Err(AstError::unsupported(operation)),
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
        "getOperator" | "getExpression" => (0, 0),
        "setOperator" | "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Update {
        operator,
        expression,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an update expression"));
    };
    match member {
        "getOperator" => Ok(RuntimeValue::Int(*operator as i64)),
        "setOperator" => {
            *operator = update_operator(&operation, &args[0])?;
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
