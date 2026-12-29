//! `FloatLiteral`: an IEEE-754 payload and a float-typed source spelling.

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
    const OPERATION: &str = "FloatLiteral.create";
    check_arity(OPERATION, args, 1, 1)?;
    let RuntimeValue::Float(value) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected Float value"));
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::FloatLiteral,
        NodeState::Literal(LiteralData::Float(*value)),
    )))
}
