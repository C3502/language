//! `ReturnStatement`: an expression or type return value.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{optional_expression_or_type, ExpressionOrTypeChild, StatementData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ReturnStatement.create";
    check_arity(OPERATION, args, 0, 1)?;
    let value = optional_expression_or_type(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ReturnStatement,
        NodeState::Statement(StatementData::Return { value }),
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
        "getValue" => (0, 0),
        "setValue" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Return { value }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a return statement"));
    };
    match member {
        "getValue" => Ok(value
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionOrTypeChild::value)),
        "setValue" => {
            *value = optional_expression_or_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
