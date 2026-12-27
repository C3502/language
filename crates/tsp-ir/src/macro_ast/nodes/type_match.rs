//! `TypeMatch`: a type-level match with ordered arms.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{children_value, type_match_arm_list, TypeChild, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeMatch.create";
    check_arity(OPERATION, args, 1, 2)?;
    let subject = TypeChild::parse(OPERATION, &args[0])?;
    let arms = type_match_arm_list(OPERATION, args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeMatch,
        NodeState::TypeNode(TypeNodeData::Match { subject, arms }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeNode(TypeNodeData::Match { arms, .. }) = &node.state else {
        return Err(node.invalid(member, "not a type match"));
    };
    match member {
        "arms" => Ok(children_value(arms.iter().map(|arm| {
            arm.value()
                .ast_handle()
                .expect("a TypeMatchArmChild always contains an AST handle")
        }))),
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
        "getSubject" => (0, 0),
        "setSubject" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Match { subject, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type match"));
    };
    match member {
        "getSubject" => Ok(subject.value()),
        "setSubject" => {
            *subject = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
