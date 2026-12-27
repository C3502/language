//! `ConditionalType`: `check extends extends ? then : else` types.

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
    const OPERATION: &str = "ConditionalType.create";
    check_arity(OPERATION, args, 4, 4)?;
    let check_type = TypeChild::parse(OPERATION, &args[0])?;
    let extends_type = TypeChild::parse(OPERATION, &args[1])?;
    let then_type = TypeChild::parse(OPERATION, &args[2])?;
    let else_type = TypeChild::parse(OPERATION, &args[3])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ConditionalType,
        NodeState::TypeNode(TypeNodeData::Conditional {
            check_type,
            extends_type,
            then_type,
            else_type,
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
    let arity = match member {
        "getCheckType" | "getExtendsType" | "getThenType" | "getElseType" => 0,
        "setCheckType" | "setExtendsType" | "setThenType" | "setElseType" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::TypeNode(TypeNodeData::Conditional {
        check_type,
        extends_type,
        then_type,
        else_type,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a conditional type"));
    };
    match member {
        "getCheckType" => Ok(check_type.value()),
        "setCheckType" => {
            *check_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getExtendsType" => Ok(extends_type.value()),
        "setExtendsType" => {
            *extends_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getThenType" => Ok(then_type.value()),
        "setThenType" => {
            *then_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getElseType" => Ok(else_type.value()),
        "setElseType" => {
            *else_type = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
