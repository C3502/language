//! `TypeStatement`: a named type statement declaration.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::statement::{required_bool, type_parameter_list_value, StatementData};
use super::type_node::TypeChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeStatement.create";
    check_arity(OPERATION, args, 2, 2)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let type_node = TypeChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeStatement,
        NodeState::Statement(StatementData::Type {
            identifier,
            type_parameters: Vec::new(),
            type_node,
            is_exported: false,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Statement(StatementData::Type {
        type_parameters,
        is_exported,
        ..
    }) = &node.state
    else {
        return Err(node.invalid(member, "not a type statement"));
    };
    match member {
        "isExported" => Ok(RuntimeValue::Bool(*is_exported)),
        "typeParameters" => Ok(type_parameter_list_value(type_parameters)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Statement(StatementData::Type { is_exported, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type statement"));
    };
    match member {
        "isExported" => *is_exported = required_bool(&operation, member, &value)?,
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let arity = match member {
        "getIdentifier" | "getType" => 0,
        "setIdentifier" | "setType" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Statement(StatementData::Type {
        identifier,
        type_node,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a type statement"));
    };
    match member {
        "getIdentifier" => Ok(identifier.value()),
        "setIdentifier" => {
            *identifier = IdentifierChild::parse(&operation, &args[0])?;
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
