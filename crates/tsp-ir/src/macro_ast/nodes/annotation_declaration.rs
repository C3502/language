//! `AnnotationDeclaration`: named annotation with an optional constructor clause.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{
    annotation_list, annotation_list_value, annotation_prefix, AnnotationChild,
};
use super::declaration::DeclarationFlags;
use super::identifier::IdentifierChild;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct AnnotationDeclarationData {
    identifier: IdentifierChild,
    parameters: Vec<ParameterChild>,
    has_constructor: bool,
    annotations: Vec<AnnotationChild>,
    flags: DeclarationFlags,
}

impl AnnotationDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::AnnotationDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            parameters: syntax
                .constructor_params
                .as_ref()
                .map_or_else(Vec::new, |parameters| {
                    source_bridge::parameters(parameters, source, module)
                }),
            has_constructor: syntax.constructor_params.is_some(),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        rendered.push_str("annotation ");
        rendered.push_str(&self.identifier.render());
        if self.has_constructor {
            rendered.push_str(" { constructor(");
            rendered.push_str(
                &self
                    .parameters
                    .iter()
                    .map(ParameterChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push_str("); }");
        } else {
            rendered.push_str(" {}");
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for parameter in &mut self.parameters {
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
    const OPERATION: &str = "AnnotationDeclaration.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let (parameters, has_constructor) = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => (Vec::new(), false),
        Some(_) => (parameter_list(OPERATION, args.get(1))?, true),
    };
    let annotations = annotation_list(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::AnnotationDeclaration,
        NodeState::AnnotationDeclaration(AnnotationDeclarationData {
            identifier,
            parameters,
            has_constructor,
            annotations,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::AnnotationDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an annotation declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::AnnotationDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an annotation declaration",
        ));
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
    let NodeState::AnnotationDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an annotation declaration",
        ));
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
