//! Storage and rendering shared by the concrete primitive literal nodes.

use super::super::core::NodeState;
use super::super::{AstError, AstNode, NodeOperations, RuntimeValue, ValueResult};
use crate::eval::value::format_float;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum LiteralData {
    Int(i64),
    String(String),
    Boolean(bool),
    Float(f64),
    Null,
    Undefined,
}

impl LiteralData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::String(value) => render_string(value),
            Self::Boolean(value) => value.to_string(),
            Self::Float(value) => render_float(*value),
            Self::Null => "null".into(),
            Self::Undefined => "undefined".into(),
        }
    }
}

pub(super) fn invoke(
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
    super::super::check_arity(&operation, args, min, max)?;
    let NodeState::Literal(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a primitive literal"));
    };
    if member == "getValue" {
        return Ok(match data {
            LiteralData::Int(value) => RuntimeValue::Int(*value),
            LiteralData::String(value) => RuntimeValue::String(value.clone()),
            LiteralData::Boolean(value) => RuntimeValue::Bool(*value),
            LiteralData::Float(value) => RuntimeValue::Float(*value),
            LiteralData::Null | LiteralData::Undefined => {
                return Err(AstError::invalid(
                    operation,
                    "this literal does not declare getValue",
                ));
            }
        });
    }
    let value = &args[0];
    match (data, value) {
        (LiteralData::Int(old), RuntimeValue::Int(new)) => *old = *new,
        (LiteralData::String(old), RuntimeValue::String(new)) => old.clone_from(new),
        (LiteralData::Boolean(old), RuntimeValue::Bool(new)) => *old = *new,
        (LiteralData::Float(old), RuntimeValue::Float(new)) => *old = *new,
        (LiteralData::Null | LiteralData::Undefined, _) => {
            return Err(AstError::invalid(
                operation,
                "this literal does not declare setValue",
            ));
        }
        _ => return Err(AstError::invalid(operation, "value has the wrong type")),
    }
    Ok(receiver.clone())
}

pub(in crate::macro_ast) fn render_string(value: &str) -> String {
    let mut rendered = String::with_capacity(value.len() + 2);
    rendered.push('"');
    for character in value.chars() {
        match character {
            '"' => rendered.push_str("\\\""),
            '\\' => rendered.push_str("\\\\"),
            '\n' => rendered.push_str("\\n"),
            '\r' => rendered.push_str("\\r"),
            '\t' => rendered.push_str("\\t"),
            '\0' => rendered.push_str("\\0"),
            '\u{2028}' => rendered.push_str("\\u{2028}"),
            '\u{2029}' => rendered.push_str("\\u{2029}"),
            character if character.is_control() => {
                rendered.push_str(&format!("\\u{{{:x}}}", u32::from(character)));
            }
            character => rendered.push(character),
        }
    }
    rendered.push('"');
    rendered
}

pub(in crate::macro_ast) fn render_float(value: f64) -> String {
    let mut rendered = format_float(value);
    if value.is_finite() && !rendered.contains(['.', 'e', 'E']) {
        rendered.push_str(".0");
    }
    rendered
}
