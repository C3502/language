//! `IfStatement`: a conditional with optional alternative branch.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::statement::{optional_statement, StatementChild, StatementData};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "IfStatement.create";
    check_arity(OPERATION, args, 2, 3)?;
    let condition = ExpressionChild::parse(OPERATION, &args[0])?;
    let then_branch = StatementChild::parse(OPERATION, &args[1])?;
    let else_branch = optional_statement(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::IfStatement,
        NodeState::Statement(StatementData::If {
            condition,
            then_branch,
            else_branch,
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
        "getCondition" | "getThenBranch" | "getElseBranch" => (0, 0),
        "setCondition" | "setThenBranch" => (1, 1),
        "setElseBranch" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::If {
        condition,
        then_branch,
        else_branch,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an if statement"));
    };
    match member {
        "getCondition" => Ok(condition.value()),
        "setCondition" => {
            *condition = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getThenBranch" => Ok(then_branch.value()),
        "setThenBranch" => {
            *then_branch = StatementChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getElseBranch" => Ok(else_branch
            .as_ref()
            .map_or(RuntimeValue::Undefined, StatementChild::value)),
        "setElseBranch" => {
            *else_branch = optional_statement(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
