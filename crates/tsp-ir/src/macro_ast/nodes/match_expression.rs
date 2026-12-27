//! `MatchExpression`: a subject expression and ordered match arms.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::match_arm::{match_arm_list, MatchArmChild};
use super::type_node::{children_value, ExpressionChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct MatchExpressionData {
    pub(in crate::macro_ast) subject: ExpressionChild,
    pub(in crate::macro_ast) arms: Vec<MatchArmChild>,
}

impl MatchExpressionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = format!("match ({}) {{", self.subject.render());
        if !self.arms.is_empty() {
            rendered.push(' ');
            rendered.push_str(
                &self
                    .arms
                    .iter()
                    .map(MatchArmChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push(' ');
        }
        rendered.push('}');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.subject.detach();
        for arm in &mut self.arms {
            arm.detach();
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
    const OPERATION: &str = "MatchExpression.create";
    check_arity(OPERATION, args, 1, 2)?;
    let subject = ExpressionChild::parse(OPERATION, &args[0])?;
    let arms = match_arm_list(OPERATION, args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::MatchExpression,
        NodeState::Expression(ExpressionData::MatchExpression(MatchExpressionData {
            subject,
            arms,
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::MatchExpression(data)) = &node.state else {
        return Err(node.invalid(member, "not a match expression"));
    };
    match member {
        "arms" => Ok(children_value(data.arms.iter().map(MatchArmChild::handle))),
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
        "getSubject" => (0, 0),
        "setSubject" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::MatchExpression(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a match expression"));
    };
    match member {
        "getSubject" => Ok(data.subject.value()),
        "setSubject" => {
            data.subject = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
