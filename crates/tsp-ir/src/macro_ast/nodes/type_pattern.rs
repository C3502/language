//! `TypePattern`: a matched type with an optional binding identifier.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::pattern::PatternData;
use super::type_node::{optional_bool, optional_identifier, required_bool, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypePattern.create";
    check_arity(OPERATION, args, 1, 3)?;
    let type_node = TypeChild::parse(OPERATION, &args[0])?;
    let identifier = optional_identifier(OPERATION, args.get(1))?;
    let is_mutable = optional_bool(OPERATION, "isMutable", args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypePattern,
        NodeState::Pattern(PatternData::Type {
            type_node,
            identifier,
            is_mutable,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Pattern(PatternData::Type { is_mutable, .. }) = &node.state else {
        return Err(node.invalid(member, "not a type pattern"));
    };
    match member {
        "isMutable" => Ok(RuntimeValue::Bool(*is_mutable)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Pattern(PatternData::Type { is_mutable, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type pattern"));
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
    let (min, max) = match member {
        "getIdentifier" | "getType" => (0, 0),
        "setIdentifier" => (0, 1),
        "setType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Pattern(PatternData::Type {
        type_node,
        identifier,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a type pattern"));
    };
    match member {
        "getIdentifier" => Ok(identifier
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setIdentifier" => {
            *identifier = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getType" => Ok(type_node.value()),
        "setType" => {
            *type_node = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
