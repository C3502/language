//! `BinaryExpression`: equality comparison selected by `isStrict`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{binary_operator, ExpressionData};
use super::type_node::{optional_bool, required_bool, ExpressionChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "BinaryExpression.create";
    check_arity(OPERATION, args, 3, 4)?;
    let left = ExpressionChild::parse(OPERATION, &args[0])?;
    let operator = binary_operator(OPERATION, &args[1])?;
    let right = ExpressionChild::parse(OPERATION, &args[2])?;
    let is_strict = optional_bool(OPERATION, "isStrict", args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::BinaryExpression,
        NodeState::Expression(ExpressionData::Binary {
            left,
            operator,
            right,
            is_strict,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::Binary { is_strict, .. }) = &node.state else {
        return Err(node.invalid(member, "not a binary expression"));
    };
    match member {
        "isStrict" => Ok(RuntimeValue::Bool(*is_strict)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::Binary { is_strict, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a binary expression"));
    };
    match member {
        "isStrict" => {
            *is_strict = required_bool(&operation, "isStrict", &value)?;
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
        "getLeft" | "getOperator" | "getRight" => (0, 0),
        "setLeft" | "setOperator" | "setRight" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Binary {
        left,
        operator,
        right,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a binary expression"));
    };
    match member {
        "getLeft" => Ok(left.value()),
        "setLeft" => {
            *left = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getOperator" => Ok(RuntimeValue::Int(*operator as i64)),
        "setOperator" => {
            *operator = binary_operator(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getRight" => Ok(right.value()),
        "setRight" => {
            *right = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
