//! `TypeParameter`: identifier, optional constraint and optional default.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::type_node::{optional_type, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeParameterData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) constraint: Option<TypeChild>,
    pub(in crate::macro_ast) default_type: Option<TypeChild>,
}

impl TypeParameterData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.identifier.render();
        if let Some(constraint) = &self.constraint {
            rendered.push_str(" extends ");
            rendered.push_str(&constraint.render());
        }
        if let Some(default_type) = &self.default_type {
            rendered.push_str(" = ");
            rendered.push_str(&default_type.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        if let Some(constraint) = &mut self.constraint {
            constraint.detach();
        }
        if let Some(default_type) = &mut self.default_type {
            default_type.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TypeParameter.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let constraint = optional_type(OPERATION, args.get(1))?;
    let default_type = optional_type(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeParameter,
        NodeState::TypeParameter(TypeParameterData {
            identifier,
            constraint,
            default_type,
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
        "getIdentifier" | "getConstraint" | "getDefault" => (0, 0),
        "setIdentifier" => (1, 1),
        "setConstraint" | "setDefault" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeParameter(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type parameter"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getConstraint" => Ok(data
            .constraint
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setConstraint" => {
            data.constraint = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getDefault" => Ok(data
            .default_type
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setDefault" => {
            data.default_type = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
