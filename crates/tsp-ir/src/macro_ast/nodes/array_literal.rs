//! `ArrayLiteral`: an ordered expression list that preserves optional holes.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::type_node::ExpressionChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ArrayLiteralData {
    pub(in crate::macro_ast) elements: Vec<Option<ExpressionChild>>,
}

impl ArrayLiteralData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::from("[");
        for (index, element) in self.elements.iter().enumerate() {
            if index > 0 {
                rendered.push_str(", ");
            }
            if let Some(element) = element {
                rendered.push_str(&element.render());
            }
        }
        if self.elements.last().is_some_and(Option::is_none) {
            rendered.push(',');
        }
        rendered.push(']');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for element in self.elements.iter_mut().flatten() {
            element.detach();
        }
    }
}

fn optional_expressions(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<Option<ExpressionChild>>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| {
                if matches!(value, RuntimeValue::Undefined) {
                    Ok(None)
                } else {
                    ExpressionChild::parse(operation, value).map(Some)
                }
            })
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Optional<Expression>[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ArrayLiteral.create";
    check_arity(OPERATION, args, 0, 1)?;
    let elements = optional_expressions(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ArrayLiteral,
        NodeState::Expression(ExpressionData::ArrayLiteral(ArrayLiteralData { elements })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::ArrayLiteral(data)) = &node.state else {
        return Err(node.invalid(member, "not an array literal"));
    };
    match member {
        "elements" => Ok(RuntimeValue::array(
            data.elements
                .iter()
                .map(|element| {
                    element
                        .as_ref()
                        .map_or(RuntimeValue::Undefined, ExpressionChild::value)
                })
                .collect(),
        )),
        _ => Err(node.unsupported(member)),
    }
}
