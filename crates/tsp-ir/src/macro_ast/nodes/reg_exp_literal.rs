//! `RegExpLiteral`: a pattern/flags pair rendered as regular-expression source.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::literal::LiteralData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "RegExpLiteral.create";
    check_arity(OPERATION, args, 1, 2)?;
    let RuntimeValue::String(pattern) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String pattern"));
    };
    let flags = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => String::new(),
        Some(RuntimeValue::String(flags)) => flags.clone(),
        Some(_) => return Err(AstError::invalid(OPERATION, "expected String flags")),
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::RegExpLiteral,
        NodeState::Literal(LiteralData::RegExp {
            pattern: pattern.clone(),
            flags,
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
    let (min, max) = match member {
        "getPattern" | "getFlags" => (0, 0),
        "setPattern" | "setFlags" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Literal(LiteralData::RegExp { pattern, flags }) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a regular expression literal",
        ));
    };
    match member {
        "getPattern" => return Ok(RuntimeValue::String(pattern.clone())),
        "setPattern" => {
            let RuntimeValue::String(value) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String pattern"));
            };
            pattern.clone_from(value);
        }
        "getFlags" => return Ok(RuntimeValue::String(flags.clone())),
        "setFlags" => {
            let RuntimeValue::String(value) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String flags"));
            };
            flags.clone_from(value);
        }
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(receiver.clone())
}
