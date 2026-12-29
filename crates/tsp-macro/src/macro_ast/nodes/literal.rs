//! Storage and rendering shared by the concrete primitive literal nodes.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult};
use crate::eval::value::format_float;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum LiteralData {
    Int(i64),
    /// A numeric token outside the runtime `Int` range. It remains typed as an
    /// integer literal for rendering, but cannot expose a lossless `getValue`.
    RawInt(String),
    String(String),
    Boolean(bool),
    Float(f64),
    /// A numeric token that the runtime cannot represent as an IEEE-754 value.
    RawFloat(String),
    RegExp {
        pattern: String,
        flags: String,
    },
    Null,
    Undefined,
}

impl LiteralData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::RawInt(value) | Self::RawFloat(value) => value.clone(),
            Self::String(value) => render_string(value),
            Self::Boolean(value) => value.to_string(),
            Self::Float(value) => render_float(*value),
            Self::RegExp { pattern, flags } => format!("/{pattern}/{flags}"),
            Self::Null => "null".into(),
            Self::Undefined => "undefined".into(),
        }
    }

    pub(in crate::macro_ast) fn render_with_source(&self, source: Option<&str>) -> String {
        source.map_or_else(|| self.render(), str::to_owned)
    }
}

pub(in crate::macro_ast) fn is_literal_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Literal
            | AstNodeKind::IntLiteral
            | AstNodeKind::StringLiteral
            | AstNodeKind::BooleanLiteral
            | AstNodeKind::FloatLiteral
            | AstNodeKind::RegExpLiteral
            | AstNodeKind::NullLiteral
            | AstNodeKind::UndefinedLiteral
    )
}

/// A validated `Literal` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct LiteralChild(AstHandle);

impl LiteralChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Literal"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_literal_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Literal"))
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
            LiteralData::RawInt(_) | LiteralData::RawFloat(_) => {
                return Err(AstError::invalid(
                    operation,
                    "this numeric literal is outside the runtime value range",
                ));
            }
            LiteralData::String(value) => RuntimeValue::String(value.clone()),
            LiteralData::Boolean(value) => RuntimeValue::Bool(*value),
            LiteralData::Float(value) => RuntimeValue::Float(*value),
            LiteralData::RegExp { .. } | LiteralData::Null | LiteralData::Undefined => {
                return Err(AstError::invalid(
                    operation,
                    "this literal does not declare getValue",
                ));
            }
        });
    }
    let value = &args[0];
    match value {
        RuntimeValue::Int(new) => match data {
            LiteralData::Int(old) => *old = *new,
            LiteralData::RawInt(_) => *data = LiteralData::Int(*new),
            _ => return Err(AstError::invalid(operation, "value has the wrong type")),
        },
        RuntimeValue::Float(new) => match data {
            LiteralData::Float(old) => *old = *new,
            LiteralData::RawFloat(_) => *data = LiteralData::Float(*new),
            _ => return Err(AstError::invalid(operation, "value has the wrong type")),
        },
        RuntimeValue::String(new) => match data {
            LiteralData::String(old) => old.clone_from(new),
            _ => return Err(AstError::invalid(operation, "value has the wrong type")),
        },
        RuntimeValue::Bool(new) => match data {
            LiteralData::Boolean(old) => *old = *new,
            _ => return Err(AstError::invalid(operation, "value has the wrong type")),
        },
        _ => match data {
            LiteralData::RegExp { .. } | LiteralData::Null | LiteralData::Undefined => {
                return Err(AstError::invalid(
                    operation,
                    "this literal does not declare setValue",
                ));
            }
            _ => return Err(AstError::invalid(operation, "value has the wrong type")),
        },
    }
    node.clear_literal_source();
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
