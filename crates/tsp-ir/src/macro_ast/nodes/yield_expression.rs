//! `YieldExpression`: optional expression-or-type value and delegation flag.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::statement::ExpressionOrTypeChild;
use super::type_node::{optional_bool, required_bool};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct YieldExpressionData {
    pub(in crate::macro_ast) value: Option<ExpressionOrTypeChild>,
    pub(in crate::macro_ast) is_delegate: bool,
}

impl YieldExpressionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::from("yield");
        if self.is_delegate {
            rendered.push('*');
        }
        if let Some(value) = &self.value {
            rendered.push(' ');
            rendered.push_str(&value.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        if let Some(value) = &mut self.value {
            value.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "YieldExpression.create";
    check_arity(OPERATION, args, 0, 2)?;
    let value = match args.first() {
        None | Some(RuntimeValue::Undefined) => None,
        Some(value) => Some(ExpressionOrTypeChild::parse(OPERATION, value)?),
    };
    let is_delegate = optional_bool(OPERATION, "isDelegate", args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::YieldExpression,
        NodeState::Expression(ExpressionData::Yield(YieldExpressionData {
            value,
            is_delegate,
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::Yield(data)) = &node.state else {
        return Err(node.invalid(member, "not a yield expression"));
    };
    match member {
        "isDelegate" => Ok(RuntimeValue::Bool(data.is_delegate)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::Yield(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a yield expression"));
    };
    match member {
        "isDelegate" => {
            data.is_delegate = required_bool(&operation, "isDelegate", &value)?;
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
    let (min, max) = match member {
        "getValue" => (0, 0),
        "setValue" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::Yield(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a yield expression"));
    };
    match member {
        "getValue" => Ok(data
            .value
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionOrTypeChild::value)),
        "setValue" => {
            data.value = match args.first() {
                None | Some(RuntimeValue::Undefined) => None,
                Some(value) => Some(ExpressionOrTypeChild::parse(&operation, value)?),
            };
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
