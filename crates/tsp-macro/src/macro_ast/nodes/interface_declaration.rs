//! `InterfaceDeclaration`: generic interface header and ordered members.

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
use super::identifier::IdentifierChild;
use super::interface_member::{
    interface_member_list, interface_member_list_value, InterfaceMemberChild,
};
use super::statement::{type_parameter_list, type_parameter_list_value, TypeParameterChild};
use super::type_node::{type_list_value, TypeChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterfaceDeclarationData {
    identifier: IdentifierChild,
    members: Vec<InterfaceMemberChild>,
    type_parameters: Vec<TypeParameterChild>,
    annotations: Vec<AnnotationChild>,
    extends: Vec<TypeChild>,
    flags: DeclarationFlags,
}

impl InterfaceDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::InterfaceDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            members: source_bridge::interface_members(&syntax.members, source, module),
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            extends: source_bridge::type_nodes(&syntax.extends, source, module),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        rendered.push_str("interface ");
        rendered.push_str(&self.identifier.render());
        rendered.push_str(&render_type_parameters(
            &self.type_parameters,
            TypeParameterChild::render,
        ));
        if !self.extends.is_empty() {
            rendered.push_str(" extends ");
            rendered.push_str(
                &self
                    .extends
                    .iter()
                    .map(TypeChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        rendered.push(' ');
        rendered.push_str(&render_braced(
            &self.members,
            InterfaceMemberChild::render,
            " ",
        ));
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
        for base in &mut self.extends {
            base.detach();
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
    const OPERATION: &str = "InterfaceDeclaration.create";
    check_arity(OPERATION, args, 1, 4)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let members = interface_member_list(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let annotations = annotation_list(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::InterfaceDeclaration,
        NodeState::InterfaceDeclaration(InterfaceDeclarationData {
            identifier,
            members,
            type_parameters,
            annotations,
            extends: Vec::new(),
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::InterfaceDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an interface declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "extends" => Ok(type_list_value(&data.extends)),
        "members" => Ok(interface_member_list_value(&data.members)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::InterfaceDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an interface declaration"));
    };
    let RuntimeValue::Bool(flag) = value else {
        return Err(AstError::invalid(operation, "expected Boolean"));
    };
    if data.flags.write(member, flag) {
        Ok(())
    } else {
        Err(AstError::unsupported(operation))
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
        "getIdentifier" => (0, 0),
        "setIdentifier" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::InterfaceDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an interface declaration"));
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
