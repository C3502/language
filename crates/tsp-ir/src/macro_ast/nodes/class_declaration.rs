//! `ClassDeclaration`: class header, heritage clauses and ordered members.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{
    annotation_list, annotation_list_value, annotation_prefix, AnnotationChild,
};
use super::class_member::{class_member_list, class_member_list_value, ClassMemberChild};
use super::declaration::{render_braced, render_type_parameters, DeclarationFlags};
use super::identifier::IdentifierChild;
use super::statement::{
    optional_expression_or_type, type_parameter_list, type_parameter_list_value,
    ExpressionOrTypeChild, TypeParameterChild,
};
use super::type_node::{type_list_value, TypeChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassDeclarationData {
    identifier: IdentifierChild,
    members: Vec<ClassMemberChild>,
    type_parameters: Vec<TypeParameterChild>,
    annotations: Vec<AnnotationChild>,
    extends: Option<ExpressionOrTypeChild>,
    implements: Vec<TypeChild>,
    is_abstract: bool,
    flags: DeclarationFlags,
}

impl ClassDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ClassDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: syntax.name.as_ref().map_or_else(
                || {
                    source_bridge::identifier(
                        &syntax::Ident {
                            name: String::new(),
                            span: anonymous_class_name_span(syntax.span, source),
                        },
                        source,
                        module,
                    )
                },
                |name| source_bridge::identifier(name, source, module),
            ),
            members: source_bridge::class_members(&syntax.members, source, module),
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            extends: syntax.extends.as_ref().map(|extends| {
                ExpressionOrTypeChild::Type(source_bridge::type_reference(extends, source, module))
            }),
            implements: source_bridge::type_nodes(&syntax.implements, source, module),
            is_abstract: syntax.is_abstract,
            flags: DeclarationFlags {
                is_exported: !matches!(syntax.export, syntax::ExportModifier::None),
                is_default_export: matches!(syntax.export, syntax::ExportModifier::ExportDefault),
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        if self.is_abstract {
            rendered.push_str("abstract ");
        }
        rendered.push_str("class ");
        rendered.push_str(&self.identifier.render());
        rendered.push_str(&render_type_parameters(
            &self.type_parameters,
            TypeParameterChild::render,
        ));
        if let Some(extends) = &self.extends {
            rendered.push_str(" extends ");
            rendered.push_str(&extends.render());
        }
        if !self.implements.is_empty() {
            rendered.push_str(" implements ");
            rendered.push_str(
                &self
                    .implements
                    .iter()
                    .map(TypeChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        rendered.push(' ');
        rendered.push_str(&render_braced(&self.members, ClassMemberChild::render, " "));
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
        if let Some(extends) = &mut self.extends {
            extends.detach();
        }
        for implemented in &mut self.implements {
            implemented.detach();
        }
    }
}

fn anonymous_class_name_span(
    span: tsp_diagnostics::Span,
    source: &SourceFile,
) -> tsp_diagnostics::Span {
    let text = source.slice(span);
    let offset = tsp_syntax::lex(span.source, text)
        .tokens
        .into_iter()
        .find(|token| token.kind == tsp_syntax::TokenKind::Keyword(tsp_syntax::Keyword::Class))
        .map_or(span.start, |token| span.start + token.span.end);
    tsp_diagnostics::Span::new(span.source, offset, offset)
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ClassDeclaration.create";
    check_arity(OPERATION, args, 1, 4)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let members = class_member_list(OPERATION, args.get(1))?;
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let annotations = annotation_list(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ClassDeclaration,
        NodeState::ClassDeclaration(ClassDeclarationData {
            identifier,
            members,
            type_parameters,
            annotations,
            extends: None,
            implements: Vec::new(),
            is_abstract: false,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not a class declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "isAbstract" => Ok(RuntimeValue::Bool(data.is_abstract)),
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "implements" => Ok(type_list_value(&data.implements)),
        "members" => Ok(class_member_list_value(&data.members)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ClassDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a class declaration"));
    };
    let flag = match &value {
        RuntimeValue::Bool(flag) => *flag,
        _ => return Err(AstError::invalid(operation, "expected Boolean")),
    };
    if data.flags.write(member, flag) {
        return Ok(());
    }
    if member == "isAbstract" {
        data.is_abstract = flag;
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
        "getIdentifier" | "getExtends" => (0, 0),
        "setIdentifier" => (1, 1),
        "setExtends" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a class declaration"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getExtends" => Ok(data
            .extends
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionOrTypeChild::value)),
        "setExtends" => {
            data.extends = optional_expression_or_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
