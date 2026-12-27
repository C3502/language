//! `IntLiteral`: a checked integer payload and its source spelling.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::literal::{self, LiteralData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(literal::invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "IntLiteral.create";
    check_arity(OPERATION, args, 1, 1)?;
    let RuntimeValue::Int(value) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected Int value"));
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::IntLiteral,
        NodeState::Literal(LiteralData::Int(*value)),
    )))
}
