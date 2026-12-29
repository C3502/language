//! `AwaitExpression`: a unary await over an expression operand.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{ExpressionData, PREC_UNARY};
use super::type_node::ExpressionChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct AwaitExpressionData {
    pub(in crate::macro_ast) expression: ExpressionChild,
}

impl AwaitExpressionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        format!("await {}", self.expression.render_at(PREC_UNARY))
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.expression.detach();
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "AwaitExpression.create";
    check_arity(OPERATION, args, 1, 1)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::AwaitExpression,
        NodeState::Expression(ExpressionData::Await(AwaitExpressionData { expression })),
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
        "getExpression" => (0, 0),
        "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Await(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an await expression"));
    };
    match member {
        "getExpression" => Ok(data.expression.value()),
        "setExpression" => {
            data.expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
