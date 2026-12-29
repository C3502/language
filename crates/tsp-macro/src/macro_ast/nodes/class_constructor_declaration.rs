//! `ClassConstructorDeclaration`: optional generics, parameters, body and access modifier.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::{push_access_modifier, ClassMemberData};
use super::parameter::{
    optional_access_modifier, parameter_list, parameter_list_value, AccessModifierValue,
    ParameterChild,
};
use super::statement::{
    optional_block, type_parameter_list, type_parameter_list_value, BlockChild, TypeParameterChild,
};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassConstructorData {
    pub(in crate::macro_ast) type_parameters: Vec<TypeParameterChild>,
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) body: Option<BlockChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl ClassConstructorData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        push_access_modifier(&mut rendered, self.access_modifier);
        rendered.push_str("constructor");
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
        if let Some(body) = &self.body {
            rendered.push(' ');
            rendered.push_str(&body.render());
        } else {
            rendered.push(';');
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for type_parameter in &mut self.type_parameters {
            type_parameter.detach();
        }
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        if let Some(body) = &mut self.body {
            body.detach();
        }
        for annotation in &mut self.annotations {
            annotation.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ClassConstructorDeclaration.create";
    check_arity(OPERATION, args, 0, 3)?;
    let parameters = parameter_list(OPERATION, args.first())?;
    let body = optional_block(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassConstructorDeclaration,
        NodeState::ClassMember(ClassMemberData::Constructor(ClassConstructorData {
            type_parameters,
            parameters,
            body,
            access_modifier: None,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::Constructor(data)) = &node.state else {
        return Err(node.invalid(member, "not a class constructor declaration"));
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
        "getBody" | "getAccessModifier" => (0, 0),
        "setBody" | "setAccessModifier" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassMember(ClassMemberData::Constructor(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class constructor declaration",
        ));
    };
    match member {
        "getBody" => Ok(data
            .body
            .as_ref()
            .map_or(RuntimeValue::Undefined, BlockChild::value)),
        "setBody" => {
            data.body = optional_block(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getAccessModifier" => Ok(data
            .access_modifier
            .map_or(RuntimeValue::Undefined, AccessModifierValue::value)),
        "setAccessModifier" => {
            data.access_modifier = optional_access_modifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
