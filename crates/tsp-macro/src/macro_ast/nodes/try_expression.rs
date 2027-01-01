//! `TryExpression`: guarded block with catch clauses yielding a tail value.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::statement::{catch_list, catch_list_value, optional_block, BlockChild, CatchChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TryExpressionData {
    body: BlockChild,
    catches: Vec<CatchChild>,
    finally_block: Option<BlockChild>,
}

impl TryExpressionData {
    pub(in crate::macro_ast) fn new(
        body: BlockChild,
        catches: Vec<CatchChild>,
        finally_block: Option<BlockChild>,
    ) -> Self {
        Self {
            body,
            catches,
            finally_block,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = format!("try {}", self.body.render());
        for catch in &self.catches {
            rendered.push(' ');
            rendered.push_str(&catch.render());
        }
        if let Some(finally_block) = &self.finally_block {
            rendered.push_str(" finally ");
            rendered.push_str(&finally_block.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.body.detach();
        for catch in &mut self.catches {
            catch.detach();
        }
        if let Some(finally_block) = &mut self.finally_block {
            finally_block.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TryExpression.create";
    check_arity(OPERATION, args, 1, 3)?;
    let body = BlockChild::parse(OPERATION, &args[0])?;
    let catches = catch_list(OPERATION, args.get(1))?;
    let finally_block = optional_block(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TryExpression,
        NodeState::Expression(ExpressionData::TryExpression(TryExpressionData {
            body,
            catches,
            finally_block,
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::TryExpression(data)) = &node.state else {
        return Err(node.invalid(member, "not a try expression"));
    };
    match member {
        "catches" => Ok(catch_list_value(&data.catches)),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getBody" | "getFinally" => (0, 0),
        "setBody" => (1, 1),
        "setFinally" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::TryExpression(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a try expression"));
    };
    match member {
        "getBody" => Ok(data.body.value()),
        "setBody" => {
            data.body = BlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getFinally" => Ok(data
            .finally_block
            .as_ref()
            .map_or(RuntimeValue::Undefined, BlockChild::value)),
        "setFinally" => {
            data.finally_block = optional_block(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
