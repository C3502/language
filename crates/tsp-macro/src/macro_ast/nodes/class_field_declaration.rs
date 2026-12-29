//! `ClassFieldDeclaration`: modified field name with optional type and initializer.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::{push_access_modifier, push_modifier, ClassMemberData};
use super::identifier::IdentifierChild;
use super::parameter::{optional_access_modifier, AccessModifierValue};
use super::statement::optional_expression;
use super::type_node::{optional_type, required_bool, ExpressionChild, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassFieldData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) type_node: Option<TypeChild>,
    pub(in crate::macro_ast) initializer: Option<ExpressionChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) is_optional: bool,
    pub(in crate::macro_ast) is_readonly: bool,
    pub(in crate::macro_ast) is_static: bool,
    pub(in crate::macro_ast) is_abstract: bool,
    pub(in crate::macro_ast) is_override: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl ClassFieldData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        push_access_modifier(&mut rendered, self.access_modifier);
        push_modifier(&mut rendered, "static", self.is_static);
        push_modifier(&mut rendered, "abstract", self.is_abstract);
        push_modifier(&mut rendered, "override", self.is_override);
        push_modifier(&mut rendered, "readonly", self.is_readonly);
        rendered.push_str(&self.identifier.render());
        if self.is_optional {
            rendered.push('?');
        }
        if let Some(type_node) = &self.type_node {
            rendered.push_str(": ");
            rendered.push_str(&type_node.render());
        }
        if let Some(initializer) = &self.initializer {
            rendered.push_str(" = ");
            rendered.push_str(&initializer.render());
        }
        rendered.push(';');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        if let Some(type_node) = &mut self.type_node {
            type_node.detach();
        }
        if let Some(initializer) = &mut self.initializer {
            initializer.detach();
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
    const OPERATION: &str = "ClassFieldDeclaration.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let type_node = optional_type(OPERATION, args.get(1))?;
    let initializer = optional_expression(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassFieldDeclaration,
        NodeState::ClassMember(ClassMemberData::Field(ClassFieldData {
            identifier,
            type_node,
            initializer,
            access_modifier: None,
            is_optional: false,
            is_readonly: false,
            is_static: false,
            is_abstract: false,
            is_override: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::Field(data)) = &node.state else {
        return Err(node.invalid(member, "not a class field declaration"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(data.is_optional)),
        "isReadonly" => Ok(RuntimeValue::Bool(data.is_readonly)),
        "isStatic" => Ok(RuntimeValue::Bool(data.is_static)),
        "isAbstract" => Ok(RuntimeValue::Bool(data.is_abstract)),
        "isOverride" => Ok(RuntimeValue::Bool(data.is_override)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ClassMember(ClassMemberData::Field(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class field declaration",
        ));
    };
    let flag = match member {
        "isOptional" => &mut data.is_optional,
        "isReadonly" => &mut data.is_readonly,
        "isStatic" => &mut data.is_static,
        "isAbstract" => &mut data.is_abstract,
        "isOverride" => &mut data.is_override,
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
        "getIdentifier" | "getType" | "getInitializer" | "getAccessModifier" => (0, 0),
        "setIdentifier" => (1, 1),
        "setType" | "setInitializer" | "setAccessModifier" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassMember(ClassMemberData::Field(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class field declaration",
        ));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getType" => Ok(data
            .type_node
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setType" => {
            data.type_node = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getInitializer" => Ok(data
            .initializer
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setInitializer" => {
            data.initializer = optional_expression(&operation, args.first())?;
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
