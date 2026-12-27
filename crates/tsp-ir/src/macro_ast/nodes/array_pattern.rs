//! `ArrayPattern`: ordered optional elements and an optional rest pattern.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::pattern::{
    optional_pattern, optional_pattern_list, optional_pattern_list_value, PatternChild, PatternData,
};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ArrayPattern.create";
    check_arity(OPERATION, args, 0, 2)?;
    let elements = optional_pattern_list(OPERATION, args.first())?;
    let rest = optional_pattern(OPERATION, args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ArrayPattern,
        NodeState::Pattern(PatternData::Array { elements, rest }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Pattern(PatternData::Array { elements, .. }) = &node.state else {
        return Err(node.invalid(member, "not an array pattern"));
    };
    match member {
        "elements" => Ok(optional_pattern_list_value(elements)),
        _ => Err(node.unsupported(member)),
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
        "getRest" => (0, 0),
        "setRest" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Pattern(PatternData::Array { rest, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an array pattern"));
    };
    match member {
        "getRest" => Ok(rest
            .as_ref()
            .map_or(RuntimeValue::Undefined, PatternChild::value)),
        "setRest" => {
            *rest = optional_pattern(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
