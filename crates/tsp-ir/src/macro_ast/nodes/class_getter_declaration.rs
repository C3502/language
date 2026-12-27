//! `ClassGetterDeclaration`: `get` accessor with optional body and return type.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::{push_access_modifier, push_modifier, ClassMemberData};
use super::identifier::IdentifierChild;
use super::parameter::{optional_access_modifier, AccessModifierValue};
use super::statement::{optional_block, BlockChild};
use super::type_node::{optional_type, required_bool, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassGetterData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) body: Option<BlockChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) is_static: bool,
    pub(in crate::macro_ast) is_abstract: bool,
    pub(in crate::macro_ast) is_async: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl ClassGetterData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        push_access_modifier(&mut rendered, self.access_modifier);
        push_modifier(&mut rendered, "static", self.is_static);
        push_modifier(&mut rendered, "abstract", self.is_abstract);
        push_modifier(&mut rendered, "async", self.is_async);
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
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ClassGetterDeclaration.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let body = optional_block(OPERATION, args.get(1))?;
    let return_type = optional_type(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassGetterDeclaration,
        NodeState::ClassMember(ClassMemberData::Getter(ClassGetterData {
            identifier,
            return_type,
            body,
            access_modifier: None,
            is_static: false,
            is_abstract: false,
            is_async: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::Getter(data)) = &node.state else {
        return Err(node.invalid(member, "not a class getter declaration"));
    };
    match member {
        "isStatic" => Ok(RuntimeValue::Bool(data.is_static)),
        "isAbstract" => Ok(RuntimeValue::Bool(data.is_abstract)),
        "isAsync" => Ok(RuntimeValue::Bool(data.is_async)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ClassMember(ClassMemberData::Getter(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class getter declaration",
        ));
    };
    let flag = match member {
        "isStatic" => &mut data.is_static,
        "isAbstract" => &mut data.is_abstract,
        "isAsync" => &mut data.is_async,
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
        "getIdentifier" | "getReturnType" | "getBody" | "getAccessModifier" => (0, 0),
        "setIdentifier" => (1, 1),
        "setReturnType" | "setBody" | "setAccessModifier" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassMember(ClassMemberData::Getter(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class getter declaration",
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
