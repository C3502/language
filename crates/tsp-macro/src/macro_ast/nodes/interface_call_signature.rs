//! `InterfaceCallSignature`: generic call signature with an implicit `unknown` return.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::interface_member::{render_signature_tail, InterfaceMemberData};
use super::keyword_type::KeywordTypeValue;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::{type_parameter_list, type_parameter_list_value, TypeParameterChild};
use super::type_node::{children_value, optional_type, type_list, TypeChild, TypeNodeData};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterfaceCallSignatureData {
    pub(in crate::macro_ast) type_parameters: Vec<TypeParameterChild>,
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) with_effects: Vec<TypeChild>,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl InterfaceCallSignatureData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&render_signature_tail(
            &self.type_parameters,
            &self.parameters,
            &self.return_type,
            &self.with_effects,
        ));
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for type_parameter in &mut self.type_parameters {
            type_parameter.detach();
        }
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        if let Some(return_type) = &mut self.return_type {
            return_type.detach();
        }
        for effect in &mut self.with_effects {
            effect.detach();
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
    const OPERATION: &str = "InterfaceCallSignature.create";
    check_arity(OPERATION, args, 0, 4)?;
    let parameters = parameter_list(OPERATION, args.first())?;
    let return_type = optional_type(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let with_effects = type_list(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InterfaceCallSignature,
        NodeState::InterfaceMember(InterfaceMemberData::CallSignature(
            InterfaceCallSignatureData {
                type_parameters,
                parameters,
                return_type,
                with_effects,
                annotations: Vec::new(),
            },
        )),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::InterfaceMember(InterfaceMemberData::CallSignature(data)) = &node.state else {
        return Err(node.invalid(member, "not an interface call signature"));
    };
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "withEffects" => Ok(children_value(
            data.with_effects.iter().map(TypeChild::handle),
        )),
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
        "getReturnType" => (0, 0),
        "setReturnType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::InterfaceMember(InterfaceMemberData::CallSignature(data)) = &mut node.state
    else {
        return Err(AstError::invalid(
            operation,
            "not an interface call signature",
        ));
    };
    match member {
        "getReturnType" => Ok(match &data.return_type {
            Some(return_type) => return_type.value(),
            None => RuntimeValue::ast(AstNode::new(
                AstNodeKind::KeywordType,
                NodeState::TypeNode(TypeNodeData::Keyword(KeywordTypeValue::unknown())),
            )),
        }),
        "setReturnType" => {
            data.return_type = Some(TypeChild::parse(&operation, &args[0])?);
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
