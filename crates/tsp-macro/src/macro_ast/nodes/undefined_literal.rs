//! `UndefinedLiteral`: the undefined literal and its source spelling.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::literal::LiteralData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "UndefinedLiteral.create";
    check_arity(OPERATION, args, 0, 0)?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::UndefinedLiteral,
        NodeState::Literal(LiteralData::Undefined),
    )))
}
