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
    let (kind, span) = match item {
        ModuleItem::Import(declaration) => (AstNodeKind::ImportDeclaration, declaration.span),
        ModuleItem::Export(declaration) => (AstNodeKind::ExportDeclaration, declaration.span),
        ModuleItem::ExportDefault(declaration) => {
            (AstNodeKind::ExportDefaultDeclaration, declaration.span)
        }
        ModuleItem::Statement(statement) => (statement_kind(&statement.kind), statement.span),
    };
    let source = snapshot.source();
    let text = source.slice(span).to_owned();
    let mut node = match item {
        ModuleItem::Import(declaration) => super::super::bridge_import(
            declaration,
            text.clone(),
            source,
            snapshot.module(),
            span.start as usize,
        ),
        ModuleItem::Export(declaration) => {
            super::super::bridge_export(declaration, text.clone(), source, snapshot.module())
        }
        ModuleItem::ExportDefault(declaration) => super::super::bridge_export_default(
            declaration,
            text.clone(),
            source,
            snapshot.module(),
        ),
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(declaration),
            ..
        }) => super::super::bridge_declaration(
            declaration,
            text.clone(),
            span,
            source,
            snapshot.module(),
            span.start as usize,
        )
        .unwrap_or_else(|| {
            AstNode::bridged_in_module(kind, text.clone(), span, source, snapshot.module())
        }),
        ModuleItem::Statement(_) => {
            AstNode::bridged_in_module(kind, text.clone(), span, source, snapshot.module())
        }
    };
    if let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = item
    {
        if let Declaration::Function(function) = declaration.as_ref() {
            if let Some(name) = &function.name {
                let start = name.span.start.saturating_sub(span.start) as usize;
                let end = name.span.end.saturating_sub(span.start) as usize;
                node.set_function_identifier_slot(
                    start..end,
                    Some((name.name.clone(), name.span)),
                    source,
                );
            } else if let Some(range) = anonymous_function_insertion(&text, span) {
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

fn bridged_value(kind: AstNodeKind, span: Span, snapshot: &SourceFileSnapshot) -> RuntimeValue {
    let source = snapshot.source();
    RuntimeValue::ast(AstNode::bridged_in_module(
        kind,
        source.slice(span).to_owned(),
        span,
        source,
        snapshot.module(),
    ))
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
                    NamespaceItem::Statement(Statement {
                        kind: StmtKind::Decl(child),
                        ..
                    }) if contains(declaration_span(child), span) => {
                        if let Some(found) = declaration_value(child, span, snapshot) {
                            return Some(found);
                        }
                        let text = snapshot.source().slice(declaration_span(child)).to_owned();
                        return super::super::bridge_declaration(
                            child,
                            text,
                            declaration_span(child),
                            snapshot.source(),
                            snapshot.module(),
                            declaration_span(child).start as usize,
                        )
                        .map(RuntimeValue::ast);
                    }
                    NamespaceItem::Import(import) if contains(import.span, span) => {
                        return Some(bridged_value(
                            AstNodeKind::ImportDeclaration,
                            import.span,
                            snapshot,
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
    super::super::bridge_declaration(
        declaration,
        text,
        declaration_span,
        snapshot.source(),
        snapshot.module(),
        declaration_span.start as usize,
    )
    .map(RuntimeValue::ast)
}

fn declaration_span(declaration: &Declaration) -> Span {
    match declaration {
        Declaration::Class(declaration) => declaration.span,
        Declaration::Interface(declaration) => declaration.span,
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
    let (kind, member_span, parameters): (_, _, Vec<&Parameter>) = match member {
        ClassMember::Field { span, .. } => (AstNodeKind::ClassFieldDeclaration, *span, vec![]),
        ClassMember::Method { span, params, .. } => (
            AstNodeKind::ClassMethodDeclaration,
            *span,
            params.iter().collect(),
        ),
        ClassMember::Getter { span, .. } => (AstNodeKind::ClassGetterDeclaration, *span, vec![]),
        ClassMember::Setter { span, param, .. } => (
            AstNodeKind::ClassSetterDeclaration,
            *span,
            vec![param.as_ref()],
        ),
        ClassMember::Constructor { span, params, .. } => (
            AstNodeKind::ClassConstructorDeclaration,
            *span,
            params.iter().collect(),
        ),
        ClassMember::StaticBlock { span, .. } => {
            (AstNodeKind::StaticBlockDeclaration, *span, vec![])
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
    Some(bridged_value(kind, member_span, snapshot))
}

fn interface_member_value(
    member: &InterfaceMember,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    let (kind, member_span, parameters): (_, _, Vec<&Parameter>) = match member {
        InterfaceMember::Field { span, .. } => {
            (AstNodeKind::InterfaceFieldDeclaration, *span, vec![])
        }
        InterfaceMember::Method { span, params, .. } => (
            AstNodeKind::InterfaceMethodDeclaration,
            *span,
            params.iter().collect(),
        ),
        InterfaceMember::Getter { span, .. } => {
            (AstNodeKind::InterfaceGetterDeclaration, *span, vec![])
        }
        InterfaceMember::Setter { span, param, .. } => (
            AstNodeKind::InterfaceSetterDeclaration,
            *span,
            vec![param.as_ref()],
        ),
        InterfaceMember::CallSignature { span, params, .. } => (
            AstNodeKind::InterfaceCallSignature,
            *span,
            params.iter().collect(),
        ),
        InterfaceMember::ConstructSignature { span, params, .. } => (
            AstNodeKind::InterfaceConstructSignature,
            *span,
            params.iter().collect(),
        ),
    };
    if !contains(member_span, span) {
        return None;
    }
    for parameter in parameters {
        if let Some(found) = parameter_value(parameter, span, snapshot) {
            return Some(found);
        }
    }
    Some(bridged_value(kind, member_span, snapshot))
}

fn parameter_value(
    parameter: &Parameter,
    span: Span,
    snapshot: &SourceFileSnapshot,
) -> Option<RuntimeValue> {
    contains(parameter.span, span)
        .then(|| bridged_value(AstNodeKind::Parameter, parameter.span, snapshot))
}

fn statement_kind(kind: &StmtKind) -> AstNodeKind {
    match kind {
        StmtKind::Block(_) => AstNodeKind::BlockStatement,
        StmtKind::Variable(_) => AstNodeKind::VariableStatement,
        StmtKind::TypeAlias(_) => AstNodeKind::TypeStatement,
        StmtKind::If(_) => AstNodeKind::IfStatement,
        StmtKind::While(_) => AstNodeKind::WhileStatement,
        StmtKind::DoWhile(_) => AstNodeKind::DoWhileStatement,
        StmtKind::For(_) => AstNodeKind::ForStatement,
        StmtKind::ForIn(_) => AstNodeKind::ForInStatement,
        StmtKind::ForOf(_) => AstNodeKind::ForOfStatement,
        StmtKind::Return(_) => AstNodeKind::ReturnStatement,
        StmtKind::Break(_) => AstNodeKind::BreakStatement,
        StmtKind::Continue(_) => AstNodeKind::ContinueStatement,
        StmtKind::Try(_) => AstNodeKind::TryStatement,
        StmtKind::Expr { .. } => AstNodeKind::ExpressionStatement,
        StmtKind::Decl(declaration) => declaration_kind(declaration),
    }
}

fn declaration_kind(declaration: &Declaration) -> AstNodeKind {
    match declaration {
        Declaration::Function(_) => AstNodeKind::FunctionDeclaration,
        Declaration::Class(_) => AstNodeKind::ClassDeclaration,
        Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
        Declaration::Enum(_) => AstNodeKind::EnumDeclaration,
        Declaration::TypeBlock(_) => AstNodeKind::TypeDeclaration,
        Declaration::Namespace(_) => AstNodeKind::NamespaceDeclaration,
        Declaration::Annotation(_) => AstNodeKind::AnnotationDeclaration,
        Declaration::Macro(_) => AstNodeKind::MacroDeclaration,
        Declaration::DeclareGlobal(_) => AstNodeKind::DeclareGlobalDeclaration,
    }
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
