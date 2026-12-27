//! `FloatConstantPattern`: `NaN`, `Infinity`, and `-Infinity` patterns.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::pattern::PatternData;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) struct FloatConstantKindValue(pub(in crate::macro_ast) u8);

impl FloatConstantKindValue {
    fn parse(operation: &str, value: &RuntimeValue) -> Result<Self, AstError> {
        match value {
            RuntimeValue::Int(0..=2) => Ok(Self(match value {
                RuntimeValue::Int(value) => *value as u8,
                _ => unreachable!(),
            })),
            _ => Err(AstError::invalid(
                operation,
                "expected FloatConstantKind.NaN, Infinity or NegativeInfinity",
            )),
        }
    }

    pub(in crate::macro_ast) fn render(self) -> &'static str {
        match self.0 {
            0 => "NaN",
            1 => "Infinity",
            2 => "-Infinity",
            _ => unreachable!("FloatConstantKindValue is validated on construction"),
        }
    }

    fn value(self) -> RuntimeValue {
        RuntimeValue::Int(i64::from(self.0))
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "FloatConstantPattern.create";
    check_arity(OPERATION, args, 1, 1)?;
    let kind = FloatConstantKindValue::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::FloatConstantPattern,
        NodeState::Pattern(PatternData::FloatConstant(kind)),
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
        "getKind" => 0,
        "setKind" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Pattern(PatternData::FloatConstant(kind)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a float constant pattern"));
    };
    match member {
        "getKind" => Ok(kind.value()),
        "setKind" => {
            *kind = FloatConstantKindValue::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
