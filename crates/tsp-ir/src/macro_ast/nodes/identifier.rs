//! Foundation `Identifier`: creation, spelling and mutation.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn identifier(name: String) -> AstNode {
    AstNode::new(AstNodeKind::Identifier, NodeState::Identifier(name))
}

/// A validated `Identifier` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct IdentifierChild(AstHandle);

impl IdentifierChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Identifier"));
        };
        let is_identifier = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::Identifier);
        is_identifier
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Identifier"))
    }

    pub(in crate::macro_ast) fn from_handle(handle: AstHandle) -> Self {
        debug_assert!(handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::Identifier));
        Self(handle)
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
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

fn factory(context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Identifier.create";
    check_arity(OPERATION, args, 1, 2)?;
    let RuntimeValue::String(name) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String name"));
    };
    let name = match args.get(1) {
        None | Some(RuntimeValue::Undefined | RuntimeValue::Bool(false)) => name.clone(),
        Some(RuntimeValue::Bool(true)) => context.unique_name(name),
        Some(_) => return Err(AstError::invalid(OPERATION, "unique must be Boolean")),
    };
    Ok(RuntimeValue::ast(identifier(name)))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let NodeState::Identifier(name) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an identifier"));
    };
    match member {
        "getName" => {
            check_arity(&operation, args, 0, 0)?;
            Ok(RuntimeValue::String(name.clone()))
        }
        "setName" => {
            check_arity(&operation, args, 1, 1)?;
            let RuntimeValue::String(new_name) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String name"));
            };
            name.clone_from(new_name);
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
