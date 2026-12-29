//! `IndexedAccessType`: an object type indexed by another type.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{TypeChild, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "IndexedAccessType.create";
    check_arity(OPERATION, args, 2, 2)?;
    let object_type = TypeChild::parse(OPERATION, &args[0])?;
    let index_type = TypeChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::IndexedAccessType,
        NodeState::TypeNode(TypeNodeData::IndexedAccess {
            object_type,
            index_type,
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
        "getObjectType" | "getIndexType" => (0, 0),
        "setObjectType" | "setIndexType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::IndexedAccess {
        object_type,
        index_type,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an indexed access type"));
    };
    match member {
        "getObjectType" => Ok(object_type.value()),
        "setObjectType" => {
            *object_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getIndexType" => Ok(index_type.value()),
        "setIndexType" => {
            *index_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
