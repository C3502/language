//! `MatchArm`: pattern, optional guarded expression, and expression or block body.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::pattern::PatternChild;
use super::statement::ExpressionOrBlockChild;
use super::type_node::ExpressionChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct MatchArmData {
    pub(in crate::macro_ast) pattern: PatternChild,
    pub(in crate::macro_ast) body: ExpressionOrBlockChild,
    pub(in crate::macro_ast) guard: Option<ExpressionChild>,
}

impl MatchArmData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.pattern.render();
        if let Some(guard) = &self.guard {
            rendered.push_str(" if (");
            rendered.push_str(&guard.render());
            rendered.push(')');
        }
        rendered.push_str(" => ");
        rendered.push_str(&self.body.render());
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.pattern.detach();
        self.body.detach();
        if let Some(guard) = &mut self.guard {
            guard.detach();
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct MatchArmChild(AstHandle);

impl MatchArmChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected MatchArm"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::MatchArm);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected MatchArm"))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

pub(in crate::macro_ast) fn match_arm_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<MatchArmChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| MatchArmChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected MatchArm[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "MatchArm.create";
    check_arity(OPERATION, args, 2, 3)?;
    let pattern = PatternChild::parse(OPERATION, &args[0])?;
    let body = ExpressionOrBlockChild::parse(OPERATION, &args[1])?;
    let guard = match args.get(2) {
        None | Some(RuntimeValue::Undefined) => None,
        Some(value) => Some(ExpressionChild::parse(OPERATION, value)?),
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::MatchArm,
        NodeState::MatchArm(MatchArmData {
            pattern,
            body,
            guard,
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
        "getPattern" | "getGuard" | "getBody" => (0, 0),
        "setPattern" | "setBody" => (1, 1),
        "setGuard" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::MatchArm(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a match arm"));
    };
    match member {
        "getPattern" => Ok(data.pattern.value()),
        "setPattern" => {
            data.pattern = PatternChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getGuard" => Ok(data
            .guard
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setGuard" => {
            data.guard = match args.first() {
                None | Some(RuntimeValue::Undefined) => None,
                Some(value) => Some(ExpressionChild::parse(&operation, value)?),
            };
            Ok(receiver.clone())
        }
        "getBody" => Ok(data.body.value()),
        "setBody" => {
            data.body = ExpressionOrBlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
