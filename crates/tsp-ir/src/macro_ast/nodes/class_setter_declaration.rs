//! `ClassSetterDeclaration`: `set` accessor with parameters and optional body.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::{push_access_modifier, push_modifier, ClassMemberData};
use super::identifier::IdentifierChild;
use super::parameter::{
    optional_access_modifier, parameter_list, parameter_list_value, AccessModifierValue,
    ParameterChild,
};
use super::statement::{optional_block, BlockChild};
use super::type_node::required_bool;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassSetterData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) body: Option<BlockChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) is_static: bool,
    pub(in crate::macro_ast) is_abstract: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl ClassSetterData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        push_access_modifier(&mut rendered, self.access_modifier);
        push_modifier(&mut rendered, "static", self.is_static);
        push_modifier(&mut rendered, "abstract", self.is_abstract);
        rendered.push_str("set ");
        rendered.push_str(&self.identifier.render());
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
        self.identifier.detach();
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
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ClassSetterDeclaration.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let parameters = parameter_list(OPERATION, args.get(1))?;
    let body = optional_block(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassSetterDeclaration,
        NodeState::ClassMember(ClassMemberData::Setter(ClassSetterData {
            identifier,
            parameters,
            body,
            access_modifier: None,
            is_static: false,
            is_abstract: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::Setter(data)) = &node.state else {
        return Err(node.invalid(member, "not a class setter declaration"));
    };
    match member {
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "isStatic" => Ok(RuntimeValue::Bool(data.is_static)),
        "isAbstract" => Ok(RuntimeValue::Bool(data.is_abstract)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ClassMember(ClassMemberData::Setter(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class setter declaration",
        ));
    };
    let flag = match member {
        "isStatic" => &mut data.is_static,
        "isAbstract" => &mut data.is_abstract,
        _ => return Err(AstError::unsupported(operation)),
    };
    *flag = required_bool(&operation, member, &value)?;
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getIdentifier" | "getBody" | "getAccessModifier" => (0, 0),
        "setIdentifier" => (1, 1),
        "setBody" | "setAccessModifier" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassMember(ClassMemberData::Setter(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class setter declaration",
        ));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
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
