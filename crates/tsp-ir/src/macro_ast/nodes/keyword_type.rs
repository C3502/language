//! `KeywordType`: `unknown`, `never`, `void`, and `this` type keywords.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::TypeNodeData;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) struct KeywordTypeValue(pub(in crate::macro_ast) u8);

impl KeywordTypeValue {
    /// The implicit `unknown` type a signature uses when no return type is written.
    pub(in crate::macro_ast) fn unknown() -> Self {
        Self(0)
    }

    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        match value {
            RuntimeValue::Int(0..=3) => Ok(Self(match value {
                RuntimeValue::Int(value) => *value as u8,
                _ => unreachable!(),
            })),
            _ => Err(AstError::invalid(
                operation,
                "expected KeywordTypeKind.Unknown, Never, Void or This",
            )),
        }
    }

    pub(in crate::macro_ast) fn value(self) -> RuntimeValue {
        RuntimeValue::Int(i64::from(self.0))
    }

    pub(in crate::macro_ast) fn render(self) -> String {
        match self.0 {
            0 => "unknown",
            1 => "never",
            2 => "void",
            3 => "this",
            _ => unreachable!("KeywordTypeValue is validated on construction"),
        }
        .into()
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "KeywordType.create";
    check_arity(OPERATION, args, 1, 1)?;
    let kind = KeywordTypeValue::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::KeywordType,
        NodeState::TypeNode(TypeNodeData::Keyword(kind)),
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
        "getKind" => (0, 0),
        "setKind" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeNode(TypeNodeData::Keyword(kind)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a keyword type"));
    };
    match member {
        "getKind" => Ok(kind.value()),
        "setKind" => {
            *kind = KeywordTypeValue::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
