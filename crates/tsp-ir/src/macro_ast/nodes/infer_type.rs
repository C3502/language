//! `InferType`: an inferred type parameter with an optional constraint.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::type_node::{optional_type, TypeChild, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "InferType.create";
    check_arity(OPERATION, args, 1, 2)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let constraint = optional_type(OPERATION, args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InferType,
        NodeState::TypeNode(TypeNodeData::Infer {
            identifier,
            constraint,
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
        "getIdentifier" | "getConstraint" => (0, 0),
        "setIdentifier" => (1, 1),
        "setConstraint" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Infer {
        identifier,
        constraint,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an infer type"));
    };
    match member {
        "getIdentifier" => Ok(identifier.value()),
        "setIdentifier" => {
            *identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getConstraint" => Ok(constraint
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setConstraint" => {
            *constraint = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
