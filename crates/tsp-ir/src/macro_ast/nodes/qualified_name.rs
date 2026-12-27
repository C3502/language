//! `QualifiedName`: nested identifier paths and fluent segment mutation.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum NameChild {
    Identifier(IdentifierChild),
    QualifiedName(AstHandle),
}

impl NameChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(
                operation,
                "expected Identifier or QualifiedName",
            ));
        };
        let kind = handle.try_borrow().ok().map(|node| node.kind());
        match kind {
            Some(AstNodeKind::Identifier) => {
                Ok(Self::Identifier(IdentifierChild::from_handle(handle)))
            }
            Some(AstNodeKind::QualifiedName) => Ok(Self::QualifiedName(handle)),
            _ => Err(AstError::invalid(
                operation,
                "expected Identifier or QualifiedName",
            )),
        }
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        match self {
            Self::Identifier(identifier) => identifier.value(),
            Self::QualifiedName(name) => RuntimeValue::from_ast_handle(Rc::clone(name)),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Identifier(identifier) => identifier.render(),
            Self::QualifiedName(name) => name.borrow().render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Identifier(identifier) => identifier.detach(),
            Self::QualifiedName(name) => {
                let cloned = name.borrow().clone_node();
                *name = Rc::new(RefCell::new(cloned));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct QualifiedNameData {
    left: NameChild,
    right: IdentifierChild,
}

impl QualifiedNameData {
    pub(in crate::macro_ast) fn new(left: NameChild, right: IdentifierChild) -> Self {
        Self { left, right }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        format!("{}.{}", self.left.render(), self.right.render())
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.left.detach();
        self.right.detach();
    }

    /// Source range of the rightmost identifier segment.
    pub(in crate::macro_ast) fn right_source_span(&self) -> Option<tsp_diagnostics::Span> {
        self.right
            .value()
            .ast_node()
            .and_then(|node| node.source_span())
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "QualifiedName.create";
    check_arity(OPERATION, args, 2, 2)?;
    let left = NameChild::parse(OPERATION, &args[0])?;
    let right = IdentifierChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::QualifiedName,
        NodeState::QualifiedName(QualifiedNameData { left, right }),
    )))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let arity = match member {
        "getLeft" | "getRight" => 0,
        "setLeft" | "setRight" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::QualifiedName(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a qualified name"));
    };
    match member {
        "getLeft" => Ok(data.left.value()),
        "getRight" => Ok(data.right.value()),
        "setLeft" => {
            data.left = NameChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "setRight" => {
            data.right = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
