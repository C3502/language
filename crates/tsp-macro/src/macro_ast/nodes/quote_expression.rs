//! `QuoteExpression`: a quoted syntax fragment with optional structural body.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RenderedText,
    RuntimeValue, ValueResult,
};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct QuoteNode(AstHandle);

impl QuoteNode {
    fn parse(operation: &str, value: &RuntimeValue) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Node"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind().is_syntax_node());
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Node"))
    }

    fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    fn render_fragment(&self) -> RenderedText {
        self.0.borrow().render_fragment()
    }

    fn render(&self) -> String {
        self.render_fragment().text
    }

    fn precedence(&self) -> u8 {
        super::expression::expression_precedence(&self.0.borrow())
            .unwrap_or(super::expression::PREC_ASSIGNMENT)
    }

    fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum QuoteData {
    Fragment(RenderedText),
    /// A quote expression parsed from source.
    ///
    /// Quote expressions are not exposed as a public list of parts in
    /// `std/ast`, but their interpolation expressions still need to remain
    /// typed so canonical rendering and clone detachment do not silently
    /// discard them. Raw parts intentionally retain their authored bytes:
    /// unlike a template quasi, quote raw text is syntax, not a decoded string
    /// value.
    Source {
        parts: Vec<QuotePartData>,
    },
    Constructed(QuoteNode),
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum QuotePartData {
    Raw(RenderedText),
    Interpolation(super::interpolation::InterpolationData),
}

impl QuoteData {
    pub(in crate::macro_ast) fn render(&self) -> RenderedText {
        match self {
            Self::Fragment(rendered) => rendered.clone(),
            Self::Source { parts } => render_parts(parts),
            Self::Constructed(body) => body.render_fragment(),
        }
    }

    pub(in crate::macro_ast) fn render_text(&self) -> String {
        match self {
            Self::Fragment(rendered) => rendered.text.clone(),
            Self::Source { parts } => {
                let body = render_parts(parts);
                format!("quote {{ {} }}", body.text)
            }
            Self::Constructed(body) => body.render(),
        }
    }

    pub(in crate::macro_ast) fn precedence(&self) -> u8 {
        match self {
            Self::Fragment(_) | Self::Source { .. } => super::expression::PREC_PRIMARY,
            Self::Constructed(body) => body.precedence(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Fragment(_) => {}
            Self::Source { parts } => {
                for part in parts {
                    if let QuotePartData::Interpolation(interpolation) = part {
                        interpolation.detach();
                    }
                }
            }
            Self::Constructed(body) => body.detach(),
        }
    }
}

fn render_parts(parts: &[QuotePartData]) -> RenderedText {
    let mut rendered = RenderedText::default();
    for part in parts {
        match part {
            QuotePartData::Raw(raw) => rendered.append(raw.clone()),
            QuotePartData::Interpolation(interpolation) => {
                rendered.append(RenderedText::from(interpolation.render()))
            }
        }
    }
    rendered
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

pub(crate) fn fragment(rendered: RenderedText) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        AstNodeKind::QuoteExpression,
        NodeState::Quote(QuoteData::Fragment(rendered)),
    ))
}

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "QuoteExpression.create";
    check_arity(OPERATION, args, 1, 1)?;
    let body = QuoteNode::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::QuoteExpression,
        NodeState::Quote(QuoteData::Constructed(body)),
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
        "getBody" => (0, 0),
        "setBody" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Quote(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a quote expression"));
    };
    match member {
        "getBody" => Ok(match data {
            QuoteData::Constructed(body) => body.value(),
            QuoteData::Fragment(rendered) => RuntimeValue::ast(AstNode::new(
                AstNodeKind::Node,
                NodeState::Rendered(rendered.clone()),
            )),
            QuoteData::Source { parts } => RuntimeValue::ast(AstNode::new(
                AstNodeKind::Node,
                NodeState::Rendered(render_parts(parts)),
            )),
        }),
        "setBody" => {
            *data = QuoteData::Constructed(QuoteNode::parse(&operation, &args[0])?);
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
