//! `LiteralType`: a literal primitive used in type position.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::literal::{render_float, render_string};
use super::type_node::TypeNodeData;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum LiteralTypeValue {
    Int(i64),
    /// A numeric literal not representable by the public runtime value type.
    RawInt(String),
    Float(f64),
    /// A numeric literal not representable by the public runtime value type.
    RawFloat(String),
    String(String),
    Boolean(bool),
}

impl LiteralTypeValue {
    fn from_runtime(operation: &str, value: &RuntimeValue) -> Result<Self, AstError> {
        match value {
            RuntimeValue::Int(value) => Ok(Self::Int(*value)),
            RuntimeValue::Float(value) => Ok(Self::Float(*value)),
            RuntimeValue::String(value) => Ok(Self::String(value.clone())),
            RuntimeValue::Bool(value) => Ok(Self::Boolean(*value)),
            _ => Err(AstError::invalid(
                operation,
                "expected Int, Float, String or Boolean value",
            )),
        }
    }

    fn value(&self) -> Result<RuntimeValue, AstError> {
        match self {
            Self::Int(value) => Ok(RuntimeValue::Int(*value)),
            Self::RawInt(_) | Self::RawFloat(_) => Err(AstError::invalid(
                "LiteralType.getValue",
                "this numeric literal is outside the runtime value range",
            )),
            Self::Float(value) => Ok(RuntimeValue::Float(*value)),
            Self::String(value) => Ok(RuntimeValue::String(value.clone())),
            Self::Boolean(value) => Ok(RuntimeValue::Bool(*value)),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::RawInt(value) | Self::RawFloat(value) => value.clone(),
            Self::Float(value) => render_float(*value),
            Self::String(value) => render_string(value),
            Self::Boolean(value) => value.to_string(),
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "LiteralType.create";
    check_arity(OPERATION, args, 1, 1)?;
    let value = LiteralTypeValue::from_runtime(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::LiteralType,
        NodeState::TypeNode(TypeNodeData::Literal(value)),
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
        "getValue" => (0, 0),
        "setValue" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Literal(value)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a literal type"));
    };
    match member {
        "getValue" => value.value(),
        "setValue" => {
            *value = LiteralTypeValue::from_runtime(&operation, &args[0])?;
            node.clear_literal_source();
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
