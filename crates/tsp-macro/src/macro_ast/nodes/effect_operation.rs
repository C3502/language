//! `EffectOperation`: one abstract operation signature of an `effect`.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{
    annotation_list, annotation_list_value, annotation_prefix, AnnotationChild,
};
use super::identifier::IdentifierChild;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::{type_parameter_list, type_parameter_list_value, TypeParameterChild};
use super::type_node::{optional_type, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EffectOperationData {
    identifier: IdentifierChild,
    type_parameters: Vec<TypeParameterChild>,
    parameters: Vec<ParameterChild>,
    return_type: Option<TypeChild>,
    annotations: Vec<AnnotationChild>,
}

impl EffectOperationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn new(
        identifier: IdentifierChild,
        type_parameters: Vec<TypeParameterChild>,
        parameters: Vec<ParameterChild>,
        return_type: Option<TypeChild>,
        annotations: Vec<AnnotationChild>,
    ) -> Self {
        Self {
            identifier,
            type_parameters,
            parameters,
            return_type,
            annotations,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.identifier.render());
        if !self.type_parameters.is_empty() {
            rendered.push('<');
            rendered.push_str(
                &self
                    .type_parameters
                    .iter()
                    .map(TypeParameterChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push('>');
        }
        rendered.push('(');
        rendered.push_str(
            &self
                .parameters
                .iter()
                .map(ParameterChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
        rendered.push(')');
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
        rendered.push(';');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for type_parameter in &mut self.type_parameters {
            type_parameter.detach();
        }
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        if let Some(return_type) = &mut self.return_type {
            return_type.detach();
        }
        for annotation in &mut self.annotations {
            annotation.detach();
        }
    }
}

/// A validated `EffectOperation` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EffectOperationChild(AstHandle);

impl EffectOperationChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected EffectOperation"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::EffectOperation);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected EffectOperation"))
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

pub(in crate::macro_ast) fn effect_operation_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<EffectOperationChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| EffectOperationChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected EffectOperation[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn effect_operation_list_value(
    operations: &[EffectOperationChild],
) -> RuntimeValue {
    RuntimeValue::array(operations.iter().map(EffectOperationChild::value).collect())
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "EffectOperation.create";
    check_arity(OPERATION, args, 1, 5)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let parameters = parameter_list(OPERATION, args.get(1))?;
    let return_type = optional_type(OPERATION, args.get(2))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(3))?;
    let annotations = annotation_list(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EffectOperation,
        NodeState::EffectOperation(EffectOperationData {
            identifier,
            type_parameters,
            parameters,
            return_type,
            annotations,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::EffectOperation(data) = &node.state else {
        return Err(node.invalid(member, "not an effect operation"));
    };
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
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
        "getIdentifier" | "getReturnType" => (0, 0),
        "setIdentifier" => (1, 1),
        "setReturnType" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::EffectOperation(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an effect operation"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getReturnType" => Ok(data
            .return_type
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setReturnType" => {
            data.return_type = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
