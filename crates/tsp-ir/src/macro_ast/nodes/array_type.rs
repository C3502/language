//! `ArrayType`: an array or readonly array type.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{optional_bool, required_bool, TypeChild, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ArrayType.create";
    check_arity(OPERATION, args, 1, 2)?;
    let element_type = TypeChild::parse(OPERATION, &args[0])?;
    let is_readonly = optional_bool(OPERATION, "isReadonly", args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ArrayType,
        NodeState::TypeNode(TypeNodeData::Array {
            element_type,
            is_readonly,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeNode(TypeNodeData::Array { is_readonly, .. }) = &node.state else {
        return Err(node.invalid(member, "not an array type"));
    };
    match member {
        "isReadonly" => Ok(RuntimeValue::Bool(*is_readonly)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::TypeNode(TypeNodeData::Array { is_readonly, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an array type"));
    };
    match member {
        "isReadonly" => {
            *is_readonly = required_bool(&operation, "isReadonly", &value)?;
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
        "getElementType" => (0, 0),
        "setElementType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Array { element_type, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an array type"));
    };
    match member {
        "getElementType" => Ok(element_type.value()),
        "setElementType" => {
            *element_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
