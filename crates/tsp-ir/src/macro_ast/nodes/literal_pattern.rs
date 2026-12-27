//! `LiteralPattern`: a matched literal with replaceable payload.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::literal::LiteralChild;
use super::pattern::PatternData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "LiteralPattern.create";
    check_arity(OPERATION, args, 1, 1)?;
    let literal = LiteralChild::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::LiteralPattern,
        NodeState::Pattern(PatternData::Literal(literal)),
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
        "getLiteral" => 0,
        "setLiteral" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Pattern(PatternData::Literal(literal)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a literal pattern"));
    };
    match member {
        "getLiteral" => Ok(literal.value()),
        "setLiteral" => {
            *literal = LiteralChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
