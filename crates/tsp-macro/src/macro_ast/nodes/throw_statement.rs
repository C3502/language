//! `ThrowStatement`: a `throw Expression;` statement.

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
    const OPERATION: &str = "ThrowStatement.create";
    check_arity(OPERATION, args, 1, 1)?;
    let Some(value) = args.first() else {
        return Err(AstError::invalid(OPERATION, "expected Expression"));
    };
    let value = ExpressionChild::parse(OPERATION, value)?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ThrowStatement,
        NodeState::Statement(StatementData::Throw { value }),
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
        "setValue" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Throw { value }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a throw statement"));
    };
    match member {
        "getValue" => Ok(value.value()),
        "setValue" => {
            let Some(next) = args.first() else {
                return Err(AstError::invalid(&operation, "expected Expression"));
            };
            *value = ExpressionChild::parse(&operation, next)?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
