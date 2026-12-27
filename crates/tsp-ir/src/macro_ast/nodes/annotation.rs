//! `Annotation`: an annotation expression with optional call arguments.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::{expression_children_value, expression_list};
use super::type_node::ExpressionChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct AnnotationData {
    pub(in crate::macro_ast) expression: ExpressionChild,
    pub(in crate::macro_ast) arguments: Option<Vec<ExpressionChild>>,
}

impl AnnotationData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = format!("@{}", self.expression.render());
        if let Some(arguments) = &self.arguments {
            rendered.push('(');
            rendered.push_str(
                &arguments
                    .iter()
                    .map(ExpressionChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push(')');
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.expression.detach();
        if let Some(arguments) = &mut self.arguments {
            for argument in arguments {
                argument.detach();
            }
        }
    }
}

/// A validated `Annotation` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct AnnotationChild(AstHandle);

impl AnnotationChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Annotation"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::Annotation);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Annotation"))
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

pub(in crate::macro_ast) fn annotation_list_value(annotations: &[AnnotationChild]) -> RuntimeValue {
    RuntimeValue::array(annotations.iter().map(AnnotationChild::value).collect())
}

pub(in crate::macro_ast) fn annotation_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<AnnotationChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| AnnotationChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Annotation[] or undefined",
        )),
    }
}

/// Renders leading annotations in source order, each followed by one space.
pub(in crate::macro_ast) fn annotation_prefix(annotations: &[AnnotationChild]) -> String {
    let mut rendered = String::new();
    for annotation in annotations {
        rendered.push_str(&annotation.render());
        rendered.push(' ');
    }
    rendered
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Annotation.create";
    check_arity(OPERATION, args, 1, 2)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    let arguments = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => None,
        Some(RuntimeValue::Array(_)) => Some(expression_list(OPERATION, args.get(1))?),
        Some(_) => {
            return Err(AstError::invalid(
                OPERATION,
                "expected Expression[] or undefined arguments",
            ))
        }
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::Annotation,
        NodeState::Annotation(AnnotationData {
            expression,
            arguments,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Annotation(data) = &node.state else {
        return Err(node.invalid(member, "not an annotation"));
    };
    match member {
        "arguments" => Ok(data.arguments.as_deref().map_or_else(
            || RuntimeValue::array(Vec::new()),
            expression_children_value,
        )),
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
        "getExpression" => (0, 0),
        "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Annotation(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an annotation"));
    };
    match member {
        "getExpression" => Ok(data.expression.value()),
        "setExpression" => {
            data.expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
