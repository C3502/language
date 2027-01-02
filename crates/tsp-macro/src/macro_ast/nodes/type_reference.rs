//! `TypeReference`: an identifier or qualified target with optional type arguments.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::qualified_name::NameChild;
use super::type_node::{children_value, type_list, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeReference.create";
    check_arity(OPERATION, args, 1, 3)?;
    let target = NameChild::parse(OPERATION, &args[0])?;
    let type_arguments = type_list(OPERATION, args.get(1))?;
    let effect_arguments = type_list(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeReference,
        NodeState::TypeNode(TypeNodeData::Reference {
            target,
            type_arguments,
            effect_arguments,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeNode(TypeNodeData::Reference {
        type_arguments,
        effect_arguments,
        ..
    }) = &node.state
    else {
        return Err(node.invalid(member, "not a type reference"));
    };
    match member {
        "typeArguments" => Ok(children_value(type_arguments.iter().map(|argument| {
            argument
                .value()
                .ast_handle()
                .expect("a TypeChild always contains an AST handle")
        }))),
        "effectArguments" => Ok(children_value(effect_arguments.iter().map(|argument| {
            argument
                .value()
                .ast_handle()
                .expect("a TypeChild always contains an AST handle")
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
        "getTarget" => (0, 0),
        "setTarget" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Reference { target, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type reference"));
    };
    match member {
        "getTarget" => Ok(target.value()),
        "setTarget" => {
            *target = NameChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
