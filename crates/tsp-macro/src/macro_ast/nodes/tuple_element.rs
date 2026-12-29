//! `TupleElement`: a labeled or unlabeled member of a tuple type.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::type_node::{optional_bool, optional_identifier, required_bool, TypeChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TupleElementData {
    pub(in crate::macro_ast) identifier: Option<IdentifierChild>,
    pub(in crate::macro_ast) type_node: TypeChild,
    pub(in crate::macro_ast) is_optional: bool,
    pub(in crate::macro_ast) is_rest: bool,
}

impl TupleElementData {
    pub(in crate::macro_ast) fn from_syntax(
        value: &syntax::TupleElement,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            identifier: value
                .label
                .as_ref()
                .map(|label| source_bridge::identifier(label, source, module)),
            type_node: source_bridge::type_node(&value.ty, source, module),
            is_optional: false,
            is_rest: value.is_rest,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_rest {
            rendered.push_str("...");
        }
        if let Some(identifier) = &self.identifier {
            rendered.push_str(&identifier.render());
            if self.is_optional {
                rendered.push('?');
            }
            rendered.push_str(": ");
            rendered.push_str(&self.type_node.render());
        } else {
            rendered.push_str(&self.type_node.render());
            if self.is_optional {
                rendered.push('?');
            }
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        if let Some(identifier) = &mut self.identifier {
            identifier.detach();
        }
        self.type_node.detach();
    }
}

/// A validated `TupleElement` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TupleElementChild(AstHandle);

impl TupleElementChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected TupleElement"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::TupleElement);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected TupleElement"))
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
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TupleElement.create";
    check_arity(OPERATION, args, 1, 3)?;
    let type_node = TypeChild::parse(OPERATION, &args[0])?;
    let is_optional = optional_bool(OPERATION, "isOptional", args.get(1))?;
    let is_rest = optional_bool(OPERATION, "isRest", args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TupleElement,
        NodeState::TupleElement(TupleElementData {
            identifier: None,
            type_node,
            is_optional,
            is_rest,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TupleElement(data) = &node.state else {
        return Err(node.invalid(member, "not a tuple element"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(data.is_optional)),
        "isRest" => Ok(RuntimeValue::Bool(data.is_rest)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::TupleElement(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a tuple element"));
    };
    match member {
        "isOptional" => data.is_optional = required_bool(&operation, "isOptional", &value)?,
        "isRest" => data.is_rest = required_bool(&operation, "isRest", &value)?,
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getIdentifier" | "getType" => (0, 0),
        "setIdentifier" => (0, 1),
        "setType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TupleElement(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a tuple element"));
    };
    match member {
        "getIdentifier" => Ok(data
            .identifier
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setIdentifier" => {
            data.identifier = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getType" => Ok(data.type_node.value()),
        "setType" => {
            data.type_node = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
