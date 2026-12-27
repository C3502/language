//! `IdentifierPattern`: a binding name with an optional mutable marker.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::pattern::PatternData;
use super::type_node::{optional_bool, required_bool};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "IdentifierPattern.create";
    check_arity(OPERATION, args, 1, 2)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let is_mutable = optional_bool(OPERATION, "isMutable", args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::IdentifierPattern,
        NodeState::Pattern(PatternData::Identifier {
            identifier,
            is_mutable,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Pattern(PatternData::Identifier { is_mutable, .. }) = &node.state else {
        return Err(node.invalid(member, "not an identifier pattern"));
    };
    match member {
        "isMutable" => Ok(RuntimeValue::Bool(*is_mutable)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Pattern(PatternData::Identifier { is_mutable, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an identifier pattern"));
    };
    match member {
        "isMutable" => {
            *is_mutable = required_bool(&operation, "isMutable", &value)?;
            Ok(())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let arity = match member {
        "getIdentifier" => 0,
        "setIdentifier" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Pattern(PatternData::Identifier { identifier, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an identifier pattern"));
    };
    match member {
        "getIdentifier" => Ok(identifier.value()),
        "setIdentifier" => {
            *identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
