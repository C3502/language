//! `OrPattern`: ordered alternative patterns.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::pattern::{pattern_list, pattern_list_value, PatternData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "OrPattern.create";
    check_arity(OPERATION, args, 0, 1)?;
    let patterns = pattern_list(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::OrPattern,
        NodeState::Pattern(PatternData::Or {
            patterns,
            source_syntax: false,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Pattern(PatternData::Or {
        patterns,
        source_syntax: _,
    }) = &node.state
    else {
        return Err(node.invalid(member, "not an or pattern"));
    };
    match member {
        "patterns" => Ok(pattern_list_value(patterns)),
        _ => Err(node.unsupported(member)),
    }
}
