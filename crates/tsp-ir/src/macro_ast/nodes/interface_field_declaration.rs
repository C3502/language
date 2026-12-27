//! `InterfaceFieldDeclaration`: optional readonly field with a required type.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::identifier::IdentifierChild;
use super::interface_member::InterfaceMemberData;
use super::type_node::{required_bool, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterfaceFieldData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) type_node: TypeChild,
    pub(in crate::macro_ast) is_optional: bool,
    pub(in crate::macro_ast) is_readonly: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl InterfaceFieldData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        if self.is_readonly {
            rendered.push_str("readonly ");
        }
        rendered.push_str(&self.identifier.render());
        if self.is_optional {
            rendered.push('?');
        }
        rendered.push_str(": ");
        rendered.push_str(&self.type_node.render());
        rendered.push(';');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        self.type_node.detach();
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
    const OPERATION: &str = "InterfaceFieldDeclaration.create";
    check_arity(OPERATION, args, 2, 2)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let type_node = TypeChild::parse(OPERATION, &args[1])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InterfaceFieldDeclaration,
        NodeState::InterfaceMember(InterfaceMemberData::Field(InterfaceFieldData {
            identifier,
            type_node,
            is_optional: false,
            is_readonly: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::InterfaceMember(InterfaceMemberData::Field(data)) = &node.state else {
        return Err(node.invalid(member, "not an interface field declaration"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(data.is_optional)),
        "isReadonly" => Ok(RuntimeValue::Bool(data.is_readonly)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::InterfaceMember(InterfaceMemberData::Field(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an interface field declaration",
        ));
    };
    let flag = match member {
        "isOptional" => &mut data.is_optional,
        "isReadonly" => &mut data.is_readonly,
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
        "getIdentifier" | "getType" => (0, 0),
        "setIdentifier" | "setType" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::InterfaceMember(InterfaceMemberData::Field(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an interface field declaration",
        ));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getType" => Ok(data.type_node.value()),
        "setType" => {
            data.type_node = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
