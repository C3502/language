//! `Interpolation`: an expression interpolated into a template or quote.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{required_bool, ExpressionChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterpolationData {
    pub(in crate::macro_ast) expression: ExpressionChild,
    pub(in crate::macro_ast) is_spread: bool,
}

impl InterpolationData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        if self.is_spread {
            format!("${{...{}}}", self.expression.render())
        } else {
            format!("${{{}}}", self.expression.render())
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.expression.detach();
    }
}

/// A validated `Interpolation` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterpolationChild(AstHandle);

impl InterpolationChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Interpolation"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::Interpolation);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Interpolation"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

pub(in crate::macro_ast) fn interpolation_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<InterpolationChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| InterpolationChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Interpolation[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn interpolation_list_value(
    interpolations: &[InterpolationChild],
) -> RuntimeValue {
    RuntimeValue::array(
        interpolations
            .iter()
            .map(InterpolationChild::value)
            .collect(),
    )
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Interpolation.create";
    check_arity(OPERATION, args, 1, 2)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    let is_spread = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => false,
        Some(value) => required_bool(OPERATION, "isSpread", value)?,
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::Interpolation,
        NodeState::Interpolation(InterpolationData {
            expression,
            is_spread,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Interpolation(data) = &node.state else {
        return Err(node.invalid(member, "not an interpolation"));
    };
    match member {
        "isSpread" => Ok(RuntimeValue::Bool(data.is_spread)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Interpolation(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an interpolation"));
    };
    match member {
        "isSpread" => {
            data.is_spread = required_bool(&operation, "isSpread", &value)?;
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
        "getExpression" => (0, 0),
        "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Interpolation(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an interpolation"));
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
