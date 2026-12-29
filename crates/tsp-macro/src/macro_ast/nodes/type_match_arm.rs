//! `TypeMatchArm`: a pattern, optional guard, and type or block body.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{optional_type, TypeChild};

#[derive(Clone, Debug)]
enum TypeMatchArmBodyData {
    Type(TypeChild),
    Block(AstHandle),
}

impl TypeMatchArmBodyData {
    fn parse(operation: &str, value: &RuntimeValue) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(
                operation,
                "expected TypeNode or BlockStatement",
            ));
        };
        let kind = handle.try_borrow().ok().map(|node| node.kind());
        match kind {
            Some(kind) if super::type_node::is_type_node_kind(kind) => {
                Ok(Self::Type(TypeChild::from_handle(operation, handle)?))
            }
            Some(AstNodeKind::BlockStatement) => Ok(Self::Block(handle)),
            _ => Err(AstError::invalid(
                operation,
                "expected TypeNode or BlockStatement",
            )),
        }
    }

    fn value(&self) -> RuntimeValue {
        match self {
            Self::Type(ty) => ty.value(),
            Self::Block(block) => RuntimeValue::from_ast_handle(Rc::clone(block)),
        }
    }

    fn render(&self) -> String {
        match self {
            Self::Type(ty) => ty.render(),
            Self::Block(block) => block.borrow().render(),
        }
    }

    fn detach(&mut self) {
        match self {
            Self::Type(ty) => ty.detach(),
            Self::Block(block) => {
                let cloned = block.borrow().clone_node();
                *block = Rc::new(RefCell::new(cloned));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeMatchArmData {
    pattern: TypeChild,
    body: TypeMatchArmBodyData,
    guard: Option<TypeChild>,
}

impl TypeMatchArmData {
    pub(in crate::macro_ast) fn from_parts(
        pattern: TypeChild,
        body: RuntimeValue,
        guard: Option<TypeChild>,
    ) -> Result<Self, AstError> {
        Ok(Self {
            pattern,
            body: TypeMatchArmBodyData::parse("TypeMatchArm source bridge", &body)?,
            guard,
        })
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.pattern.render();
        if let Some(guard) = &self.guard {
            rendered.push_str(" if ");
            rendered.push_str(&guard.render());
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

/// A validated `TypeMatchArm` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeMatchArmChild(AstHandle);

impl TypeMatchArmChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected TypeMatchArm"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::TypeMatchArm);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected TypeMatchArm"))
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

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeMatchArm.create";
    check_arity(OPERATION, args, 2, 3)?;
    let pattern = TypeChild::parse(OPERATION, &args[0])?;
    let body = TypeMatchArmBodyData::parse(OPERATION, &args[1])?;
    let guard = optional_type(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeMatchArm,
        NodeState::TypeMatchArm(TypeMatchArmData {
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
    let NodeState::TypeMatchArm(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type match arm"));
    };
    match member {
        "getPattern" => Ok(data.pattern.value()),
        "setPattern" => {
            data.pattern = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getGuard" => Ok(data
            .guard
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setGuard" => {
            data.guard = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getBody" => Ok(data.body.value()),
        "setBody" => {
            data.body = TypeMatchArmBodyData::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
