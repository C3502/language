//! `DoWhileStatement`: a postcondition loop.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{optional_identifier, StatementChild, StatementData};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "DoWhileStatement.create";
    check_arity(OPERATION, args, 2, 2)?;
    let condition = ExpressionChild::parse(OPERATION, &args[0])?;
    let body = StatementChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::DoWhileStatement,
        NodeState::Statement(StatementData::DoWhile {
            label: None,
            condition,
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
        "getLabel" | "getBody" | "getCondition" => (0, 0),
        "setLabel" => (0, 1),
        "setBody" | "setCondition" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::DoWhile {
        label,
        condition,
        body,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a do-while statement"));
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
        "getCondition" => Ok(condition.value()),
        "setCondition" => {
            *condition = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
