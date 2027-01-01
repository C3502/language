//! `CatchClause`: optional pattern, guard and block body.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::effect_catch_pattern::optional_effect_catch;
use super::statement::{optional_expression, optional_pattern, BlockChild, StatementData};
use super::type_node::ExpressionChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "CatchClause.create";
    check_arity(OPERATION, args, 1, 4)?;
    let body = BlockChild::parse(OPERATION, &args[0])?;
    let pattern = optional_pattern(OPERATION, args.get(1))?;
    let guard = optional_expression(OPERATION, args.get(2))?;
    let effect = optional_effect_catch(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::CatchClause,
        NodeState::Statement(StatementData::Catch {
            pattern,
            effect,
            guard,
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
        "getPattern" | "getGuard" | "getBody" | "getEffect" => (0, 0),
        "setPattern" | "setGuard" | "setEffect" => (0, 1),
        "setBody" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Statement(StatementData::Catch {
        pattern,
        effect,
        guard,
        body,
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not a catch clause"));
    };
    match member {
        "getPattern" => Ok(pattern
            .as_ref()
            .map_or(RuntimeValue::Undefined, |pattern| pattern.value())),
        "setPattern" => {
            *pattern = optional_pattern(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getEffect" => Ok(effect
            .as_ref()
            .map_or(RuntimeValue::Undefined, |effect| effect.value())),
        "setEffect" => {
            *effect = optional_effect_catch(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getGuard" => Ok(guard
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setGuard" => {
            *guard = optional_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getBody" => Ok(body.value()),
        "setBody" => {
            *body = BlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
