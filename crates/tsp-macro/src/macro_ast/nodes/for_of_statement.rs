//! `ForOfStatement`: iterable loop with an optional await flag.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{
    optional_identifier, required_bool, BindingChild, LoopBinding, StatementChild, StatementData,
};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ForOfStatement.create";
    check_arity(OPERATION, args, 3, 4)?;
    let binding = LoopBinding::parse(OPERATION, &args[0])?;
    let expression = ExpressionChild::parse(OPERATION, &args[1])?;
    let body = StatementChild::parse(OPERATION, &args[2])?;
    let is_await = match args.get(3) {
        None | Some(RuntimeValue::Undefined) => false,
        Some(value) => required_bool(OPERATION, "isAwait", value)?,
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ForOfStatement,
        NodeState::Statement(StatementData::ForOf {
            label: None,
            binding,
            expression,
            body,
            is_await,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Statement(StatementData::ForOf { is_await, .. }) = &node.state else {
        return Err(node.invalid(member, "not a for-of statement"));
    };
    match member {
        "isAwait" => Ok(RuntimeValue::Bool(*is_await)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Statement(StatementData::ForOf { is_await, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a for-of statement"));
    };
    match member {
        "isAwait" => *is_await = required_bool(&operation, member, &value)?,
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
        "getLabel" | "getBody" | "getBinding" | "getExpression" => (0, 0),
        "setLabel" => (0, 1),
        "setBody" | "setBinding" | "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::ForOf {
        label,
        binding,
        expression,
        body,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a for-of statement"));
    };
    match member {
        "getLabel" => Ok(label
            .as_ref()
            .map_or(RuntimeValue::Undefined, |label| label.value())),
        "setLabel" => {
            *label = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getBody" => Ok(body.value()),
        "setBody" => {
            *body = StatementChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getBinding" => Ok(binding.value()),
        "setBinding" => {
            binding.set_binding(BindingChild::parse(&operation, &args[0])?);
            Ok(receiver.clone())
        }
        "getExpression" => Ok(expression.value()),
        "setExpression" => {
            *expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
