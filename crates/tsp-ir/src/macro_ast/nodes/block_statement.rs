//! `BlockStatement`: ordered statements in a braced block.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::statement::{statement_list, statement_list_value, StatementData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "BlockStatement.create";
    check_arity(OPERATION, args, 0, 1)?;
    let statements = statement_list(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block { statements }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Statement(StatementData::Block { statements }) = &node.state else {
        return Err(node.invalid(member, "not a block statement"));
    };
    match member {
        "statements" => Ok(statement_list_value(statements)),
        _ => Err(node.unsupported(member)),
    }
}
