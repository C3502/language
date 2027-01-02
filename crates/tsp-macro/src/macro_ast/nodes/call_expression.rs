//! `CallExpression`: calls, constructor calls and explicit type arguments.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{expression_children_value, expression_list, ExpressionData};
use super::statement::BlockChild;
use super::type_node::{children_value, required_bool, type_list, ExpressionChild, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "CallExpression.create";
    check_arity(OPERATION, args, 1, 4)?;
    let callee = ExpressionChild::parse(OPERATION, &args[0])?;
    let arguments = expression_list(OPERATION, args.get(1))?;
    let type_arguments = type_list(OPERATION, args.get(2))?;
    let effect_arguments = type_list(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::CallExpression,
        NodeState::Expression(ExpressionData::Call {
            callee,
            arguments,
            type_arguments,
            effect_arguments,
            is_optional: false,
            is_new: false,
            trailing_closure: None,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::Call {
        arguments,
        type_arguments,
        effect_arguments,
        is_optional,
        is_new,
        trailing_closure,
        ..
    }) = &node.state
    else {
        return Err(node.invalid(member, "not a call expression"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(*is_optional)),
        "isNew" => Ok(RuntimeValue::Bool(*is_new)),
        "isTrailingClosure" => Ok(RuntimeValue::Bool(trailing_closure.is_some())),
        "arguments" => Ok(expression_children_value(arguments)),
        "typeArguments" => Ok(children_value(type_arguments.iter().map(TypeChild::handle))),
        "effectArguments" => Ok(children_value(
            effect_arguments.iter().map(TypeChild::handle),
        )),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::Call {
        is_optional,
        is_new,
        trailing_closure,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a call expression"));
    };
    match member {
        "isOptional" => {
            *is_optional = required_bool(&operation, "isOptional", &value)?;
        }
        "isNew" => {
            *is_new = required_bool(&operation, "isNew", &value)?;
        }
        "isTrailingClosure" => {
            let enabled = required_bool(&operation, "isTrailingClosure", &value)?;
            if enabled && trailing_closure.is_none() {
                *trailing_closure = Some(BlockChild::empty());
            } else if !enabled {
                *trailing_closure = None;
            }
        }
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
    let (min, max) = match member {
        "getCallee" => (0, 0),
        "setCallee" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Call { callee, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a call expression"));
    };
    match member {
        "getCallee" => Ok(callee.value()),
        "setCallee" => {
            *callee = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
