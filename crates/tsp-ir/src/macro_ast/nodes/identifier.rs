//! Foundation `Identifier`: creation, spelling and mutation.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn identifier(name: String) -> AstNode {
    AstNode::new(AstNodeKind::Identifier, NodeState::Identifier(name))
}

fn factory(context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Identifier.create";
    check_arity(OPERATION, args, 1, 2)?;
    let RuntimeValue::String(name) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String name"));
    };
    let name = match args.get(1) {
        None | Some(RuntimeValue::Undefined | RuntimeValue::Bool(false)) => name.clone(),
        Some(RuntimeValue::Bool(true)) => context.unique_name(name),
        Some(_) => return Err(AstError::invalid(OPERATION, "unique must be Boolean")),
    };
    Ok(RuntimeValue::ast(identifier(name)))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let NodeState::Identifier(name) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an identifier"));
    };
    match member {
        "getName" => {
            check_arity(&operation, args, 0, 0)?;
            Ok(RuntimeValue::String(name.clone()))
        }
        "setName" => {
            check_arity(&operation, args, 1, 1)?;
            let RuntimeValue::String(new_name) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String name"));
            };
            name.clone_from(new_name);
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
