//! `SourceFile`: immutable source text and typed top-level syntax nodes.

use std::ops::Range;
use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Declaration, ModuleItem, Statement, StmtKind};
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
    snapshot.syntax().items.iter().find_map(|item| {
        let item_span = match item {
            ModuleItem::Import(declaration) => declaration.span,
            ModuleItem::Export(declaration) => declaration.span,
            ModuleItem::ExportDefault(declaration) => declaration.span,
            ModuleItem::Statement(statement) => statement.span,
        };
        (item_span.source == span.source
            && item_span.start <= span.start
            && span.end <= item_span.end)
            .then(|| item_value(item, snapshot))
    })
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
