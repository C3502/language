//! `EffectDeclaration`: generic effect header and ordered abstract operations.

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
use super::effect_operation::{
    effect_operation_list, effect_operation_list_value, EffectOperationChild,
};
use super::identifier::IdentifierChild;
use super::statement::{type_parameter_list, type_parameter_list_value, TypeParameterChild};
use super::type_node::{type_list_value, TypeChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EffectDeclarationData {
    identifier: IdentifierChild,
    operations: Vec<EffectOperationChild>,
    type_parameters: Vec<TypeParameterChild>,
    annotations: Vec<AnnotationChild>,
    extends: Vec<TypeChild>,
    flags: DeclarationFlags,
}

impl EffectDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::EffectDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            operations: source_bridge::effect_operations(&syntax.operations, source, module),
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            extends: syntax
                .extends
                .iter()
                .map(|reference| source_bridge::type_reference(reference, source, module))
                .collect(),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        rendered.push_str("effect ");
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
            &self.operations,
            EffectOperationChild::render,
            " ",
        ));
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for operation in &mut self.operations {
            operation.detach();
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
    const OPERATION: &str = "EffectDeclaration.create";
    check_arity(OPERATION, args, 1, 5)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let operations = effect_operation_list(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let extends = super::type_node::type_list(OPERATION, args.get(3))?;
    let annotations = annotation_list(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EffectDeclaration,
        NodeState::EffectDeclaration(EffectDeclarationData {
            identifier,
            operations,
            type_parameters,
            annotations,
            extends,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::EffectDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an effect declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "extends" => Ok(type_list_value(&data.extends)),
        "operations" => Ok(effect_operation_list_value(&data.operations)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::EffectDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an effect declaration"));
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
    let NodeState::EffectDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an effect declaration"));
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
