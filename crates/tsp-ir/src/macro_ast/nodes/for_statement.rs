//! `ForStatement`: a classic three-slot loop.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{
    optional_expression, optional_identifier, optional_statement_or_expression, StatementChild,
    StatementData,
};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ForStatement.create";
    check_arity(OPERATION, args, 4, 4)?;
    let initializer = optional_statement_or_expression(OPERATION, args.first())?;
    let condition = optional_expression(OPERATION, args.get(1))?;
    let update = optional_expression(OPERATION, args.get(2))?;
    let body = StatementChild::parse(OPERATION, &args[3])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ForStatement,
        NodeState::Statement(StatementData::For {
            label: None,
            initializer,
            condition,
            update,
            body,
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
    let (min, max) = match member {
        "getLabel" | "getBody" | "getInitializer" | "getCondition" | "getUpdate" => (0, 0),
        "setInitializer" | "setCondition" | "setUpdate" => (0, 1),
        "setLabel" => (0, 1),
        "setBody" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::For {
        label,
        initializer,
        condition,
        update,
        body,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a for statement"));
    };
    match member {
        "getLabel" => Ok(label
            .as_ref()
            .map_or(RuntimeValue::Undefined, |label| label.value())),
        "setLabel" => {
            *label = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getInitializer" => Ok(initializer
            .as_ref()
            .map_or(RuntimeValue::Undefined, |value| value.value())),
        "setInitializer" => {
            *initializer = optional_statement_or_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getCondition" => Ok(condition
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setCondition" => {
            *condition = optional_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getUpdate" => Ok(update
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setUpdate" => {
            *update = optional_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getBody" => Ok(body.value()),
        "setBody" => {
            *body = StatementChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
