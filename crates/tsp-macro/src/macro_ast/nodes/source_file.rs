//! `SourceFile`: immutable source text and typed top-level syntax nodes.

use std::ops::Range;
use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ClassMember, Declaration, InterfaceMember, ModuleItem, NamespaceItem, Parameter, Statement,
    StmtKind,
};
use tsp_syntax::{lex, Keyword, TokenKind};

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::source_position::SourcePositionData;
use crate::eval::host::SourceFileSnapshot;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct SourceFileData {
    snapshot: Arc<SourceFileSnapshot>,
}

impl SourceFileData {
    pub(in crate::macro_ast) fn source(&self) -> &tsp_diagnostics::SourceFile {
        self.snapshot.source()
    }

    pub(in crate::macro_ast) fn snapshot(&self) -> &SourceFileSnapshot {
        &self.snapshot
    }

    pub(in crate::macro_ast) fn module(&self) -> Option<tsp_sema::ModuleId> {
        self.snapshot.module()
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn value(snapshot: Arc<SourceFileSnapshot>) -> RuntimeValue {
    let position = SourcePositionData::new(snapshot.root_span(), snapshot.source());
    let mut node = AstNode::new(
        AstNodeKind::SourceFile,
        NodeState::SourceFile(SourceFileData { snapshot }),
    );
    node.position = Some(position);
    RuntimeValue::ast(node)
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::SourceFile(data) = &node.state else {
        return Err(node.invalid(member, "not a source file"));
    };
    match member {
        "statements" => Ok(statement_values(data.snapshot())),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    _receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    if !matches!(member, "getSourcePath" | "getSourceText") {
        return Err(AstError::unsupported(operation));
    }
    check_arity(&operation, args, 0, 0)?;
    let NodeState::SourceFile(data) = &node.state else {
        return Err(node.invalid(member, "not a source file"));
    };
    let value = match member {
        "getSourcePath" => data.source().path(),
        "getSourceText" => data.source().text(),
        _ => unreachable!(),
    };
    Ok(RuntimeValue::String(value.to_owned()))
}

fn statement_values(snapshot: &SourceFileSnapshot) -> RuntimeValue {
    RuntimeValue::array(
        snapshot
            .syntax()
            .items
            .iter()
            .map(|item| item_value(item, snapshot))
            .collect(),
    )
}

fn item_value(item: &ModuleItem, snapshot: &SourceFileSnapshot) -> RuntimeValue {
    let source = snapshot.source();
    let mut node = match item {
        ModuleItem::Import(declaration) => super::super::source_bridge::import(
            declaration,
            source.slice(declaration.span).to_owned(),
            source,
            snapshot.module(),
            declaration.span.start as usize,
        ),
        ModuleItem::Export(declaration) => super::super::source_bridge::export(
            declaration,
            source.slice(declaration.span).to_owned(),
            source,
            snapshot.module(),
            0,
        ),
        ModuleItem::ExportDefault(declaration) => super::super::source_bridge::export_default(
            declaration,
            source.slice(declaration.span).to_owned(),
            source,
            snapshot.module(),
            0,
        ),
        ModuleItem::Statement(statement) => {
            super::super::source_bridge::statement_node(statement, source, snapshot.module())
        }
    };
    if let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = item
    {
        if let Declaration::Function(function) = declaration.as_ref() {
            let span = function.span;
            let text = source.slice(span);
            if let Some(name) = &function.name {
                let start = name.span.start.saturating_sub(span.start) as usize;
                let end = name.span.end.saturating_sub(span.start) as usize;
                node.set_function_identifier_slot(
                    start..end,
                    Some((name.name.clone(), name.span)),
                    source,
                );
            } else if let Some(range) = anonymous_function_insertion(text, span) {
                node.set_function_identifier_slot(range, None, source);
            }
        }
    }
    RuntimeValue::ast(node)
}

pub(in crate::macro_ast) fn item_value_for_span(
    snapshot: &SourceFileSnapshot,
    span: Span,
) -> Option<RuntimeValue> {
    for item in &snapshot.syntax().items {
        let outer = item_span(item);
        if !contains(outer, span) {
            continue;
        }
        if let ModuleItem::Statement(statement) = item {
            if let StmtKind::Decl(declaration) = &statement.kind {
                if let Some(value) = declaration_value(declaration, span, snapshot) {
                    return Some(value);
                }
            }
        }
        return Some(item_value(item, snapshot));
    }
    None
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.source == inner.source && outer.start <= inner.start && inner.end <= outer.end
}

fn item_span(item: &ModuleItem) -> Span {
    match item {
        ModuleItem::Import(declaration) => declaration.span,
        ModuleItem::Export(declaration) => declaration.span,
        ModuleItem::ExportDefault(declaration) => declaration.span,
        ModuleItem::Statement(statement) => statement.span,
    }
}

fn declaration_value(
    declaration: &Declaration,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    if !contains(declaration_span(declaration), span) {
        return None;
    }
    match declaration {
        Declaration::Class(class) => {
            for member in &class.members {
                if let Some(found) = class_member_value(member, span, snapshot) {
                    return Some(found);
                }
            }
        }
        Declaration::Effect(_) => {}
        Declaration::Interface(interface) => {
            for member in &interface.members {
                if let Some(found) = interface_member_value(member, span, snapshot) {
                    return Some(found);
                }
            }
        }
        Declaration::Enum(enumeration) => {
            if let tsp_syntax::ast::EnumBody::Tagged(members) = &enumeration.body {
                for member in members {
                    for parameter in &member.params {
                        if let Some(found) = parameter_value(parameter, span, snapshot) {
                            return Some(found);
                        }
                    }
                }
            }
        }
        Declaration::Function(function) => {
            for parameter in &function.params {
                if let Some(found) = parameter_value(parameter, span, snapshot) {
                    return Some(found);
                }
            }
        }
        Declaration::Macro(macro_declaration) => {
            for parameter in &macro_declaration.params {
                if let Some(found) = parameter_value(parameter, span, snapshot) {
                    return Some(found);
                }
            }
        }
        Declaration::Annotation(annotation) => {
            for parameter in annotation.constructor_params.iter().flatten() {
                if let Some(found) = parameter_value(parameter, span, snapshot) {
                    return Some(found);
                }
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                match item {
                    NamespaceItem::Statement(
                        statement @ Statement {
                            kind: StmtKind::Decl(child),
                            ..
                        },
                    ) if contains(statement.span, span) => {
                        if contains(declaration_span(child), span) {
                            if let Some(found) = declaration_value(child, span, snapshot) {
                                return Some(found);
                            }
                        }
                        return Some(super::super::source_bridge::statement_value(
                            statement,
                            snapshot.source(),
                            snapshot.module(),
                        ));
                    }
                    NamespaceItem::Import(import) if contains(import.span, span) => {
                        return Some(RuntimeValue::ast(super::super::source_bridge::import(
                            import,
                            snapshot.source().slice(import.span).to_owned(),
                            snapshot.source(),
                            snapshot.module(),
                            import.span.start as usize,
                        )));
                    }
                    NamespaceItem::Export(export) if contains(export.span, span) => {
                        return Some(RuntimeValue::ast(super::super::source_bridge::export(
                            export,
                            snapshot.source().slice(export.span).to_owned(),
                            snapshot.source(),
                            snapshot.module(),
                            0,
                        )));
                    }
                    NamespaceItem::Statement(statement) if contains(statement.span, span) => {
                        return Some(super::super::source_bridge::statement_value(
                            statement,
                            snapshot.source(),
                            snapshot.module(),
                        ));
                    }
                    _ => {}
                }
            }
        }
        Declaration::TypeBlock(_) | Declaration::DeclareGlobal(_) => {}
    }
    let declaration_span = declaration_span(declaration);
    let text = snapshot.source().slice(declaration_span).to_owned();
    Some(RuntimeValue::ast(super::super::bridge_declaration(
        declaration,
        text,
        declaration_span,
        snapshot.source(),
        snapshot.module(),
        declaration_span.start as usize,
    )))
}

fn declaration_span(declaration: &Declaration) -> Span {
    match declaration {
        Declaration::Class(declaration) => declaration.span,
        Declaration::Interface(declaration) => declaration.span,
        Declaration::Effect(declaration) => declaration.span,
        Declaration::Enum(declaration) => declaration.span,
        Declaration::TypeBlock(declaration) => declaration.span,
        Declaration::Function(declaration) => declaration.span,
        Declaration::Namespace(declaration) => declaration.span,
        Declaration::Annotation(declaration) => declaration.span,
        Declaration::Macro(declaration) => declaration.span,
        Declaration::DeclareGlobal(declaration) => declaration.span,
    }
}

fn class_member_value(
    member: &ClassMember,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    let (member_span, parameters): (_, Vec<&Parameter>) = match member {
        ClassMember::Field { span, .. } => (*span, vec![]),
        ClassMember::Method { span, params, .. } => (*span, params.iter().collect()),
        ClassMember::Getter { span, .. } => (*span, vec![]),
        ClassMember::Setter { span, param, .. } => (*span, vec![param.as_ref()]),
        ClassMember::Constructor { span, params, .. } => (*span, params.iter().collect()),
        ClassMember::StaticBlock { span, .. } => (*span, vec![]),
    };
    if !contains(member_span, span) {
        return None;
    }
    for parameter in parameters {
        if let Some(found) = parameter_value(parameter, span, snapshot) {
            return Some(found);
        }
    }
    Some(super::super::source_bridge::class_member_value(
        member,
        snapshot.source(),
        snapshot.module(),
    ))
}

fn interface_member_value(
    member: &InterfaceMember,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    let (member_span, parameters): (_, Vec<&Parameter>) = match member {
        InterfaceMember::Field { span, .. } => (*span, vec![]),
        InterfaceMember::Method { span, params, .. } => (*span, params.iter().collect()),
        InterfaceMember::Getter { span, .. } => (*span, vec![]),
        InterfaceMember::Setter { span, param, .. } => (*span, vec![param.as_ref()]),
        InterfaceMember::CallSignature { span, params, .. } => (*span, params.iter().collect()),
        InterfaceMember::ConstructSignature { span, params, .. } => {
            (*span, params.iter().collect())
        }
    };
    if !contains(member_span, span) {
        return None;
    }
    for parameter in parameters {
        if let Some(found) = parameter_value(parameter, span, snapshot) {
            return Some(found);
        }
    }
    Some(super::super::source_bridge::interface_member_value(
        member,
        snapshot.source(),
        snapshot.module(),
    ))
}

fn parameter_value(
    parameter: &Parameter,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    contains(parameter.span, span).then(|| {
        super::super::source_bridge::parameter_value(
            parameter,
            snapshot.source(),
            snapshot.module(),
        )
    })
}

fn anonymous_function_insertion(text: &str, span: Span) -> Option<Range<usize>> {
    let tokens = lex(span.source, text).tokens;
    let mut tokens = tokens
        .iter()
        .skip_while(|token| token.kind != TokenKind::Keyword(Keyword::Function));
    let function = tokens.next()?;
    let end = tokens
        .next()
        .filter(|token| token.kind == TokenKind::Star)
        .map_or(function.span.end, |star| star.span.end);
    Some(function.span.start as usize..end as usize)
}
