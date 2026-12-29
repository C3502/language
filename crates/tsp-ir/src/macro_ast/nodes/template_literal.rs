//! `TemplateLiteral`: static quasi segments and ordered interpolations.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{ExpressionData, PREC_CALL};
use super::interpolation::{interpolation_list, interpolation_list_value, InterpolationChild};
use super::type_node::{ExpressionChild, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TemplateLiteralData {
    pub(in crate::macro_ast) quasis: Vec<String>,
    /// Source-backed raw quasi bytes. The public `quasis` values remain
    /// decoded, but deep canonical rendering must not rewrite authored escape
    /// spellings before a mutation occurs.
    pub(in crate::macro_ast) raw_quasis: Option<Vec<String>>,
    pub(in crate::macro_ast) interpolations: Vec<InterpolationChild>,
    pub(in crate::macro_ast) tag: Option<ExpressionChild>,
    pub(in crate::macro_ast) type_args: Vec<TypeChild>,
}

impl TemplateLiteralData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if let Some(tag) = &self.tag {
            rendered.push_str(&tag.render_at(PREC_CALL));
            if !self.type_args.is_empty() {
                rendered.push('<');
                rendered.push_str(
                    &self
                        .type_args
                        .iter()
                        .map(TypeChild::render)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                rendered.push('>');
            }
        }
        rendered.push('`');
        for (index, interpolation) in self.interpolations.iter().enumerate() {
            if let Some(quasi) = self.quasis.get(index) {
                push_quasi(
                    &mut rendered,
                    quasi,
                    self.raw_quasis
                        .as_ref()
                        .and_then(|quasis| quasis.get(index))
                        .map(String::as_str),
                );
            }
            rendered.push_str(&interpolation.render());
        }
        if let Some(quasi) = self.quasis.get(self.interpolations.len()) {
            push_quasi(
                &mut rendered,
                quasi,
                self.raw_quasis
                    .as_ref()
                    .and_then(|quasis| quasis.get(self.interpolations.len()))
                    .map(String::as_str),
            );
        }
        for (index, quasi) in self
            .quasis
            .iter()
            .enumerate()
            .skip(self.interpolations.len() + 1)
        {
            push_quasi(
                &mut rendered,
                quasi,
                self.raw_quasis
                    .as_ref()
                    .and_then(|quasis| quasis.get(index))
                    .map(String::as_str),
            );
        }
        rendered.push('`');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for interpolation in &mut self.interpolations {
            interpolation.detach();
        }
        if let Some(tag) = &mut self.tag {
            tag.detach();
        }
        for type_arg in &mut self.type_args {
            type_arg.detach();
        }
    }

    pub(in crate::macro_ast) fn precedence(&self) -> u8 {
        if self.tag.is_some() {
            PREC_CALL
        } else {
            super::expression::PREC_PRIMARY
        }
    }
}

fn push_quasi(rendered: &mut String, quasi: &str, raw: Option<&str>) {
    if let Some(raw) = raw {
        rendered.push_str(raw);
        return;
    }
    let mut characters = quasi.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => rendered.push_str("\\\\"),
            '`' => rendered.push_str("\\`"),
            '$' if characters.peek() == Some(&'{') => rendered.push_str("\\$"),
            '\r' => rendered.push_str("\\r"),
            character => rendered.push(character),
        }
    }
}

fn string_list(operation: &str, value: Option<&RuntimeValue>) -> Result<Vec<String>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| match value {
                RuntimeValue::String(value) => Ok(value.clone()),
                _ => Err(AstError::invalid(
                    operation,
                    "expected String[] or undefined quasis",
                )),
            })
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected String[] or undefined quasis",
        )),
    }
}

fn quasis_value(quasis: &[String]) -> RuntimeValue {
    RuntimeValue::array(quasis.iter().cloned().map(RuntimeValue::String).collect())
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TemplateLiteral.create";
    check_arity(OPERATION, args, 0, 3)?;
    let quasis = string_list(OPERATION, args.first())?;
    let interpolations = interpolation_list(OPERATION, args.get(1))?;
    let tag = match args.get(2) {
        None | Some(RuntimeValue::Undefined) => None,
        Some(value) => Some(ExpressionChild::parse(OPERATION, value)?),
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TemplateLiteral,
        NodeState::Expression(ExpressionData::TemplateLiteral(TemplateLiteralData {
            quasis,
            raw_quasis: None,
            interpolations,
            tag,
            type_args: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::TemplateLiteral(data)) = &node.state else {
        return Err(node.invalid(member, "not a template literal"));
    };
    match member {
        "quasis" => Ok(quasis_value(&data.quasis)),
        "interpolations" => Ok(interpolation_list_value(&data.interpolations)),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getTag" => (0, 0),
        "setTag" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::TemplateLiteral(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a template literal"));
    };
    match member {
        "getTag" => Ok(data
            .tag
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setTag" => {
            data.tag = match args.first() {
                None | Some(RuntimeValue::Undefined) => None,
                Some(value) => Some(ExpressionChild::parse(&operation, value)?),
            };
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
