//! `EnumPattern`: an enum expression with optional tagged payload patterns.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::pattern::{pattern_list, pattern_list_value, PatternData};
use super::type_node::{optional_bool, required_bool, ExpressionChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "EnumPattern.create";
    check_arity(OPERATION, args, 1, 3)?;
    let enum_expression = ExpressionChild::parse(OPERATION, &args[0])?;
    let arguments = pattern_list(OPERATION, args.get(1))?;
    let is_tagged = optional_bool(OPERATION, "isTagged", args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EnumPattern,
        NodeState::Pattern(PatternData::Enum {
            enum_expression,
            arguments,
            is_tagged,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Pattern(PatternData::Enum {
        arguments,
        is_tagged,
        ..
    }) = &node.state
    else {
        return Err(node.invalid(member, "not an enum pattern"));
    };
    match member {
        "arguments" => Ok(pattern_list_value(arguments)),
        "isTagged" => Ok(RuntimeValue::Bool(*is_tagged)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Pattern(PatternData::Enum { is_tagged, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an enum pattern"));
    };
    match member {
        "isTagged" => {
            *is_tagged = required_bool(&operation, "isTagged", &value)?;
            Ok(())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let arity = match member {
        "getEnumExpression" => 0,
        "setEnumExpression" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Pattern(PatternData::Enum {
        enum_expression, ..
    }) = &mut node.state
    else {
        return Err(AstError::invalid(operation, "not an enum pattern"));
    };
    match member {
        "getEnumExpression" => Ok(enum_expression.value()),
        "setEnumExpression" => {
            *enum_expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
