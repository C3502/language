//! `ImportExpression`: a dynamic import with a string module specifier.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::literal::render_string;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ImportExpressionData {
    pub(in crate::macro_ast) from: String,
}

impl ImportExpressionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        format!("import({})", render_string(&self.from))
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ImportExpression.create";
    check_arity(OPERATION, args, 1, 1)?;
    let RuntimeValue::String(from) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String from"));
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ImportExpression,
        NodeState::Expression(ExpressionData::Import(ImportExpressionData {
            from: from.clone(),
        })),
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
        "getFrom" => (0, 0),
        "setFrom" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Import(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an import expression"));
    };
    match member {
        "getFrom" => Ok(RuntimeValue::String(data.from.clone())),
        "setFrom" => {
            let RuntimeValue::String(from) = &args[0] else {
                return Err(AstError::invalid(&operation, "expected String from"));
            };
            data.from.clone_from(from);
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
