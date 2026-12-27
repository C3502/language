//! `EnumDeclaration`: enum header and ordered constant/tagged members.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{
    annotation_list, annotation_list_value, annotation_prefix, AnnotationChild,
};
use super::declaration::{render_braced, render_type_parameters, DeclarationFlags};
use super::enum_member::{
    any_enum_member_is_tagged, enum_member_list, enum_member_list_value, EnumMemberChild,
    EnumMemberData,
};
use super::identifier::IdentifierChild;
use super::statement::{type_parameter_list, type_parameter_list_value, TypeParameterChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EnumDeclarationData {
    identifier: IdentifierChild,
    members: Vec<EnumMemberChild>,
    type_parameters: Vec<TypeParameterChild>,
    annotations: Vec<AnnotationChild>,
    is_tagged: bool,
    flags: DeclarationFlags,
}

impl EnumDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::EnumDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        let members = match &syntax.body {
            syntax::EnumBody::Constant(members) => members
                .iter()
                .map(|member| {
                    let data = EnumMemberData::from_constant(member, source, module);
                    let node = source_bridge::data_node(
                        AstNodeKind::EnumMember,
                        NodeState::EnumMember(data),
                        source.slice(member.span).to_owned(),
                        member.span,
                        source,
                        module,
                    );
                    EnumMemberChild::parse("EnumDeclaration.members", &RuntimeValue::ast(node))
                        .expect("parsed enum member")
                })
                .collect(),
            syntax::EnumBody::Tagged(members) => members
                .iter()
                .map(|member| {
                    let data = EnumMemberData::from_tagged(member, source, module);
                    let node = source_bridge::data_node(
                        AstNodeKind::EnumMember,
                        NodeState::EnumMember(data),
                        source.slice(member.span).to_owned(),
                        member.span,
                        source,
                        module,
                    );
                    EnumMemberChild::parse("EnumDeclaration.members", &RuntimeValue::ast(node))
                        .expect("parsed enum member")
                })
                .collect(),
        };
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            members,
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            is_tagged: matches!(syntax.body, syntax::EnumBody::Tagged(_)),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        rendered.push_str("enum ");
        rendered.push_str(&self.identifier.render());
        rendered.push_str(&render_type_parameters(
            &self.type_parameters,
            TypeParameterChild::render,
        ));
        rendered.push(' ');
        rendered.push_str(&render_braced(&self.members, EnumMemberChild::render, ", "));
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for member in &mut self.members {
            member.detach();
        }
        for parameter in &mut self.type_parameters {
            parameter.detach();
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
    const OPERATION: &str = "EnumDeclaration.create";
    check_arity(OPERATION, args, 1, 4)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let members = enum_member_list(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let annotations = annotation_list(OPERATION, args.get(3))?;
    let is_tagged = any_enum_member_is_tagged(&members);
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EnumDeclaration,
        NodeState::EnumDeclaration(EnumDeclarationData {
            identifier,
            members,
            type_parameters,
            annotations,
            is_tagged,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::EnumDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an enum declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "isTagged" => Ok(RuntimeValue::Bool(data.is_tagged)),
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "members" => Ok(enum_member_list_value(&data.members)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::EnumDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an enum declaration"));
    };
    let RuntimeValue::Bool(flag) = value else {
        return Err(AstError::invalid(operation, "expected Boolean"));
    };
    if data.flags.write(member, flag) {
        return Ok(());
    }
    if member == "isTagged" {
        data.is_tagged = flag;
        return Ok(());
    }
    Err(AstError::unsupported(operation))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getIdentifier" => (0, 0),
        "setIdentifier" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::EnumDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an enum declaration"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
