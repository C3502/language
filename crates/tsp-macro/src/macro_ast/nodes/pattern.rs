//! Closed state and typed children shared by all concrete pattern nodes.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::AstHandle;
use super::super::{AstError, AstNodeKind, NodeOperations, RuntimeValue};
use super::float_constant_pattern::FloatConstantKindValue;
use super::identifier::IdentifierChild;
use super::literal::LiteralChild;
use super::type_node::{ExpressionChild, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

/// Kind-specific pattern payload. Every syntax child is validated at the
/// boundary and stored as its concrete typed wrapper.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum PatternData {
    Identifier {
        identifier: IdentifierChild,
        is_mutable: bool,
    },
    Wildcard,
    Literal(LiteralChild),
    FloatConstant(FloatConstantKindValue),
    Type {
        type_node: TypeChild,
        identifier: Option<IdentifierChild>,
        is_mutable: bool,
    },
    Or {
        patterns: Vec<PatternChild>,
        /// Source syntax uses a parenthesized `||` expression, while the
        /// public factory's historical `toString()` contract uses ` | `.
        /// Keep this distinction internal so source bridging is lossless
        /// without changing the public AST contract.
        source_syntax: bool,
    },
    Array {
        elements: Vec<Option<PatternChild>>,
        rest: Option<PatternChild>,
    },
    Enum {
        enum_expression: ExpressionChild,
        arguments: Vec<PatternChild>,
        is_tagged: bool,
    },
}

impl PatternData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Identifier {
                identifier,
                is_mutable,
            } => {
                if *is_mutable {
                    format!("let {}", identifier.render())
                } else {
                    identifier.render()
                }
            }
            Self::Wildcard => "_".into(),
            Self::Literal(literal) => literal.render(),
            Self::FloatConstant(kind) => kind.render().into(),
            Self::Type {
                type_node,
                identifier,
                is_mutable,
            } => match identifier {
                Some(identifier) => format!(
                    "({}{}: {})",
                    if *is_mutable { "let " } else { "" },
                    identifier.render(),
                    type_node.render()
                ),
                None => type_node.render(),
            },
            Self::Or {
                patterns,
                source_syntax,
            } => {
                let separator = if *source_syntax { " || " } else { " | " };
                let rendered = patterns
                    .iter()
                    .map(PatternChild::render)
                    .collect::<Vec<_>>()
                    .join(separator);
                if *source_syntax {
                    format!("({rendered})")
                } else {
                    rendered
                }
            }
            Self::Array { elements, rest } => {
                let mut rendered = String::from("[");
                for (index, element) in elements.iter().enumerate() {
                    if index > 0 {
                        rendered.push_str(", ");
                    }
                    if let Some(element) = element {
                        rendered.push_str(&element.render());
                    }
                }
                if let Some(rest) = rest {
                    if !elements.is_empty() {
                        rendered.push_str(", ");
                    }
                    rendered.push_str("...");
                    rendered.push_str(&rest.render());
                } else if elements.last().is_some_and(Option::is_none) {
                    // A trailing hole has no valid parser spelling without a
                    // following element. Keep it explicit and deterministic;
                    // when a rest follows, its separator already terminates
                    // the hole without creating a double comma.
                    rendered.push(',');
                }
                rendered.push(']');
                rendered
            }
            Self::Enum {
                enum_expression,
                arguments,
                is_tagged,
            } => {
                let mut rendered = enum_expression.render();
                if *is_tagged {
                    rendered.push('(');
                    rendered.push_str(
                        &arguments
                            .iter()
                            .map(PatternChild::render)
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    rendered.push(')');
                }
                rendered
            }
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Identifier { identifier, .. } => identifier.detach(),
            Self::Wildcard | Self::FloatConstant(_) => {}
            Self::Literal(literal) => literal.detach(),
            Self::Type {
                type_node,
                identifier,
                ..
            } => {
                type_node.detach();
                if let Some(identifier) = identifier {
                    identifier.detach();
                }
            }
            Self::Or { patterns, .. } => {
                for pattern in patterns {
                    pattern.detach();
                }
            }
            Self::Array { elements, rest } => {
                for element in elements.iter_mut().flatten() {
                    element.detach();
                }
                if let Some(rest) = rest {
                    rest.detach();
                }
            }
            Self::Enum {
                enum_expression,
                arguments,
                ..
            } => {
                enum_expression.detach();
                for argument in arguments {
                    argument.detach();
                }
            }
        }
    }
}

/// A validated `Pattern` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct PatternChild(AstHandle);

impl PatternChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Pattern"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_pattern_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Pattern"))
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

fn is_pattern_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Pattern
            | AstNodeKind::BindingPattern
            | AstNodeKind::IdentifierPattern
            | AstNodeKind::WildcardPattern
            | AstNodeKind::LiteralPattern
            | AstNodeKind::FloatConstantPattern
            | AstNodeKind::TypePattern
            | AstNodeKind::OrPattern
            | AstNodeKind::ArrayPattern
            | AstNodeKind::EnumPattern
    )
}

pub(in crate::macro_ast) fn pattern_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<PatternChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| PatternChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Pattern[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn optional_pattern_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<Option<PatternChild>>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| {
                if matches!(value, RuntimeValue::Undefined) {
                    Ok(None)
                } else {
                    PatternChild::parse(operation, value).map(Some)
                }
            })
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Optional<Pattern>[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn optional_pattern(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<PatternChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => PatternChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn pattern_list_value(patterns: &[PatternChild]) -> RuntimeValue {
    RuntimeValue::array(patterns.iter().map(PatternChild::value).collect())
}

pub(in crate::macro_ast) fn optional_pattern_list_value(
    patterns: &[Option<PatternChild>],
) -> RuntimeValue {
    RuntimeValue::array(
        patterns
            .iter()
            .map(|pattern| {
                pattern
                    .as_ref()
                    .map_or(RuntimeValue::Undefined, PatternChild::value)
            })
            .collect(),
    )
}
