//! `SuperExpression`: the `super` keyword.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::expression::ExpressionData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "SuperExpression.create";
    check_arity(OPERATION, args, 0, 0)?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::SuperExpression,
        NodeState::Expression(ExpressionData::Super),
    )))
}
