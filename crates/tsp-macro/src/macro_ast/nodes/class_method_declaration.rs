//! `ClassMethodDeclaration`: generic signature with optional body and modifiers.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::{push_access_modifier, push_modifier, ClassMemberData};
use super::declaration::render_type_parameters;
use super::identifier::IdentifierChild;
use super::parameter::{
    optional_access_modifier, parameter_list, parameter_list_value, AccessModifierValue,
    ParameterChild,
};
use super::statement::{optional_block, type_parameter_list_value, BlockChild, TypeParameterChild};
use super::type_node::{
    children_value, optional_type, render_with_effects, required_bool, type_list, TypeChild,
};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassMethodData {
    pub(in crate::macro_ast) identifier: IdentifierChild,
    pub(in crate::macro_ast) is_optional: bool,
    pub(in crate::macro_ast) type_parameters: Vec<TypeParameterChild>,
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) with_effects: Vec<TypeChild>,
    pub(in crate::macro_ast) body: Option<BlockChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) is_static: bool,
    pub(in crate::macro_ast) is_abstract: bool,
    pub(in crate::macro_ast) is_override: bool,
    pub(in crate::macro_ast) is_async: bool,
    pub(in crate::macro_ast) is_generator: bool,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl ClassMethodData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        push_access_modifier(&mut rendered, self.access_modifier);
        push_modifier(&mut rendered, "static", self.is_static);
        push_modifier(&mut rendered, "abstract", self.is_abstract);
        push_modifier(&mut rendered, "override", self.is_override);
        push_modifier(&mut rendered, "async", self.is_async);
        if self.is_generator {
            rendered.push('*');
        }
        rendered.push_str(&self.identifier.render());
        if self.is_optional {
            rendered.push('?');
        }
        rendered.push_str(&render_type_parameters(&self.type_parameters));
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
        rendered.push_str(&render_with_effects(&self.with_effects));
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
    const OPERATION: &str = "ClassMethodDeclaration.create";
    check_arity(OPERATION, args, 1, 5)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let parameters = parameter_list(OPERATION, args.get(1))?;
    let body = optional_block(OPERATION, args.get(2))?;
    let return_type = optional_type(OPERATION, args.get(3))?;
    let with_effects = type_list(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassMethodDeclaration,
        NodeState::ClassMember(ClassMemberData::Method(ClassMethodData {
            identifier,
            is_optional: false,
            type_parameters: Vec::new(),
            parameters,
            return_type,
            with_effects,
            body,
            access_modifier: None,
            is_static: false,
            is_abstract: false,
            is_override: false,
            is_async: false,
            is_generator: false,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::Method(data)) = &node.state else {
        return Err(node.invalid(member, "not a class method declaration"));
    };
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "withEffects" => Ok(children_value(
            data.with_effects.iter().map(TypeChild::handle),
        )),
        "isStatic" => Ok(RuntimeValue::Bool(data.is_static)),
        "isAbstract" => Ok(RuntimeValue::Bool(data.is_abstract)),
        "isOverride" => Ok(RuntimeValue::Bool(data.is_override)),
        "isAsync" => Ok(RuntimeValue::Bool(data.is_async)),
        "isGenerator" => Ok(RuntimeValue::Bool(data.is_generator)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ClassMember(ClassMemberData::Method(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class method declaration",
        ));
    };
    let flag = match member {
        "isStatic" => &mut data.is_static,
        "isAbstract" => &mut data.is_abstract,
        "isOverride" => &mut data.is_override,
        "isAsync" => &mut data.is_async,
        "isGenerator" => &mut data.is_generator,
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
    let NodeState::ClassMember(ClassMemberData::Method(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a class method declaration",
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
