//! `ExpressionStatement`: an expression evaluated for its effects.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::StatementData;
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ExpressionStatement.create";
    check_arity(OPERATION, args, 1, 1)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ExpressionStatement,
        NodeState::Statement(StatementData::Expression {
            expression,
            has_semicolon: true,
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
    let arity = match member {
        "getExpression" => 0,
        "setExpression" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Statement(StatementData::Expression { expression, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an expression statement"));
    };
    match member {
        "getExpression" => Ok(expression.value()),
        "setExpression" => {
            *expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
