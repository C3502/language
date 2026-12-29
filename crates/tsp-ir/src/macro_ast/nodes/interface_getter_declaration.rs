//! `InterfaceGetterDeclaration`: `get` accessor with optional type and body.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::identifier::IdentifierChild;
use super::interface_member::InterfaceMemberData;
use super::statement::{optional_block, BlockChild};
use super::type_node::{optional_type, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterfaceGetterData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) body: Option<BlockChild>,
    pub(in crate::macro_ast) is_default: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl InterfaceGetterData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self, declaration_file: bool) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        if self.is_default && (declaration_file || self.body.is_none()) {
            rendered.push_str("default ");
        }
        rendered.push_str("get ");
        rendered.push_str(&self.identifier.render());
        rendered.push_str("()");
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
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
        if let Some(return_type) = &mut self.return_type {
            return_type.detach();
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
    const OPERATION: &str = "InterfaceGetterDeclaration.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let return_type = optional_type(OPERATION, args.get(1))?;
    let body = optional_block(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InterfaceGetterDeclaration,
        NodeState::InterfaceMember(InterfaceMemberData::Getter(InterfaceGetterData {
            identifier,
            return_type,
            body,
            is_default: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::InterfaceMember(InterfaceMemberData::Getter(data)) = &node.state else {
        return Err(node.invalid(member, "not an interface getter declaration"));
    };
    match member {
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
        "getIdentifier" | "getReturnType" | "getBody" => (0, 0),
        "setIdentifier" => (1, 1),
        "setReturnType" | "setBody" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::InterfaceMember(InterfaceMemberData::Getter(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an interface getter declaration",
        ));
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
        "getBody" => Ok(data
            .body
            .as_ref()
            .map_or(RuntimeValue::Undefined, BlockChild::value)),
        "setBody" => {
            data.body = optional_block(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
