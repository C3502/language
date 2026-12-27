//! `MemberExpression`: `object.identifier` or `object?.identifier`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::identifier::IdentifierChild;
use super::type_node::{optional_bool, required_bool, ExpressionChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "MemberExpression.create";
    check_arity(OPERATION, args, 2, 3)?;
    let object = ExpressionChild::parse(OPERATION, &args[0])?;
    let identifier = IdentifierChild::parse(OPERATION, &args[1])?;
    let is_optional = optional_bool(OPERATION, "isOptional", args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::MemberExpression,
        NodeState::Expression(ExpressionData::Member {
            object,
            identifier,
            is_optional,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::Member { is_optional, .. }) = &node.state else {
        return Err(node.invalid(member, "not a member expression"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(*is_optional)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::Member { is_optional, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a member expression"));
    };
    match member {
        "isOptional" => {
            *is_optional = required_bool(&operation, "isOptional", &value)?;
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
        "getObject" | "getIdentifier" => (0, 0),
        "setObject" | "setIdentifier" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Member {
        object, identifier, ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a member expression"));
    };
    match member {
        "getObject" => Ok(object.value()),
        "setObject" => {
            *object = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getIdentifier" => Ok(identifier.value()),
        "setIdentifier" => {
            *identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
