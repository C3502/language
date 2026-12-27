//! `VariableStatement`: lexical binding declarations.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{
    optional_expression, required_bool, BindingChild, StatementData, VariableKindValue,
};
use super::type_node::{optional_type, ExpressionChild, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "VariableStatement.create";
    check_arity(OPERATION, args, 2, 4)?;
    let variable_kind = VariableKindValue::parse(OPERATION, &args[0])?;
    let pattern = BindingChild::parse(OPERATION, &args[1])?;
    let type_node = optional_type(OPERATION, args.get(2))?;
    let initializer = optional_expression(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::VariableStatement,
        NodeState::Statement(StatementData::Variable {
            variable_kind,
            pattern,
            type_node,
            initializer,
            is_await: false,
            is_exported: false,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Statement(StatementData::Variable {
        is_await,
        is_exported,
        ..
    }) = &node.state
    else {
        return Err(node.invalid(member, "not a variable statement"));
    };
    match member {
        "isAwait" => Ok(RuntimeValue::Bool(*is_await)),
        "isExported" => Ok(RuntimeValue::Bool(*is_exported)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Statement(StatementData::Variable {
        is_await,
        is_exported,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a variable statement"));
    };
    match member {
        "isAwait" => *is_await = required_bool(&operation, member, &value)?,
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
    let (min, max) = match member {
        "getVariableKind" | "getPattern" | "getType" | "getInitializer" => (0, 0),
        "setVariableKind" | "setPattern" => (1, 1),
        "setType" | "setInitializer" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Variable {
        variable_kind,
        pattern,
        type_node,
        initializer,
        ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a variable statement"));
    };
    match member {
        "getVariableKind" => Ok(variable_kind.value()),
        "setVariableKind" => {
            *variable_kind = VariableKindValue::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getPattern" => Ok(pattern.value()),
        "setPattern" => {
            *pattern = BindingChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getType" => Ok(type_node
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setType" => {
            *type_node = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getInitializer" => Ok(initializer
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setInitializer" => {
            *initializer = optional_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
