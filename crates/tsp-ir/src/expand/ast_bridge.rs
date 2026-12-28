//! AST node <-> [`RuntimeValue`] bridging and macro result rendering.

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;
use tsp_syntax::ast::{
    Annotation, ClassMember, Declaration, ExportDeclaration, ExportDefaultDeclaration, Ident,
    ImportDeclaration, InterfaceMember, Statement, StmtKind,
};
use tsp_syntax::{lex, Keyword, TokenKind};

use crate::eval::value::InternalState;
use crate::macro_ast::{AstNode, AstNodeKind as Kind, RenderedText};
use crate::RuntimeValue;

/// One annotatable parser target. Only bridged operations collect node-specific
/// data; unsupported nodes keep their source text and range, not dynamic fields.
pub(crate) struct TargetNode<'a> {
    pub annotations: &'a [Annotation],
    pub kind: Kind,
    pub span: Span,
    function_identifier: Option<&'a Ident>,
    syntax: TargetSyntax<'a>,
}

enum TargetSyntax<'a> {
    None,
    Declaration(&'a Declaration),
    Statement(&'a Statement),
    ClassMember(&'a ClassMember),
    InterfaceMember(&'a InterfaceMember),
    Import(&'a ImportDeclaration),
    Export(&'a ExportDeclaration),
    ExportDefault(&'a ExportDefaultDeclaration),
}

impl<'a> TargetNode<'a> {
    fn new(annotations: &'a [Annotation], kind: Kind, span: Span) -> Self {
        Self {
            annotations,
            kind,
            span,
            function_identifier: None,
            syntax: TargetSyntax::None,
        }
    }
}

pub(crate) fn statement_target(statement: &Statement) -> TargetNode<'_> {
    let kind = match &statement.kind {
        StmtKind::Block(_) => Kind::BlockStatement,
        StmtKind::Variable(_) => Kind::VariableStatement,
        StmtKind::TypeAlias(_) => Kind::TypeStatement,
        StmtKind::If(_) => Kind::IfStatement,
        StmtKind::While(_) => Kind::WhileStatement,
        StmtKind::DoWhile(_) => Kind::DoWhileStatement,
        StmtKind::For(_) => Kind::ForStatement,
        StmtKind::ForIn(_) => Kind::ForInStatement,
        StmtKind::ForOf(_) => Kind::ForOfStatement,
        StmtKind::Return(_) => Kind::ReturnStatement,
        StmtKind::Break(_) => Kind::BreakStatement,
        StmtKind::Continue(_) => Kind::ContinueStatement,
        StmtKind::Try(_) => Kind::TryStatement,
        StmtKind::Expr { .. } => Kind::ExpressionStatement,
        StmtKind::Decl(declaration) => return declaration_target(declaration),
    };
    TargetNode {
        annotations: &statement.annotations,
        kind,
        span: statement.span,
        function_identifier: None,
        syntax: TargetSyntax::Statement(statement),
    }
}

pub(crate) fn import_target(declaration: &ImportDeclaration) -> TargetNode<'_> {
    TargetNode {
        annotations: &declaration.annotations,
        kind: Kind::ImportDeclaration,
        span: declaration.span,
        function_identifier: None,
        syntax: TargetSyntax::Import(declaration),
    }
}

pub(crate) fn export_target(declaration: &ExportDeclaration) -> TargetNode<'_> {
    TargetNode {
        annotations: &declaration.annotations,
        kind: Kind::ExportDeclaration,
        span: declaration.span,
        function_identifier: None,
        syntax: TargetSyntax::Export(declaration),
    }
}

pub(crate) fn export_default_target(declaration: &ExportDefaultDeclaration) -> TargetNode<'_> {
    TargetNode {
        annotations: &declaration.annotations,
        kind: Kind::ExportDefaultDeclaration,
        span: declaration.span,
        function_identifier: None,
        syntax: TargetSyntax::ExportDefault(declaration),
    }
}

pub(crate) fn interface_member_target(member: &InterfaceMember) -> TargetNode<'_> {
    let (kind, annotations, span) = match member {
        InterfaceMember::Field {
            annotations, span, ..
        } => (Kind::InterfaceFieldDeclaration, annotations, span),
        InterfaceMember::Method {
            annotations, span, ..
        } => (Kind::InterfaceMethodDeclaration, annotations, span),
        InterfaceMember::Getter {
            annotations, span, ..
        } => (Kind::InterfaceGetterDeclaration, annotations, span),
        InterfaceMember::Setter {
            annotations, span, ..
        } => (Kind::InterfaceSetterDeclaration, annotations, span),
        InterfaceMember::CallSignature {
            annotations, span, ..
        } => (Kind::InterfaceCallSignature, annotations, span),
        InterfaceMember::ConstructSignature {
            annotations, span, ..
        } => (Kind::InterfaceConstructSignature, annotations, span),
    };
    TargetNode {
        annotations,
        kind,
        span: *span,
        function_identifier: None,
        syntax: TargetSyntax::InterfaceMember(member),
    }
}

pub(crate) fn class_member_target(member: &ClassMember) -> Option<TargetNode<'_>> {
    let (kind, annotations, span) = match member {
        ClassMember::Field {
            annotations, span, ..
        } => (Kind::ClassFieldDeclaration, annotations, span),
        ClassMember::Method {
            annotations, span, ..
        } => (Kind::ClassMethodDeclaration, annotations, span),
        ClassMember::Getter {
            annotations, span, ..
        } => (Kind::ClassGetterDeclaration, annotations, span),
        ClassMember::Setter {
            annotations, span, ..
        } => (Kind::ClassSetterDeclaration, annotations, span),
        ClassMember::Constructor {
            annotations, span, ..
        } => (Kind::ClassConstructorDeclaration, annotations, span),
        ClassMember::StaticBlock { .. } => return None,
    };
    Some(TargetNode {
        annotations,
        kind,
        span: *span,
        function_identifier: None,
        syntax: TargetSyntax::ClassMember(member),
    })
}

fn declaration_target(declaration: &Declaration) -> TargetNode<'_> {
    let mut target = match declaration {
        Declaration::Function(decl) => TargetNode {
            kind: Kind::FunctionDeclaration,
            span: decl.span,
            annotations: &decl.annotations,
            function_identifier: decl.name.as_ref(),
            syntax: TargetSyntax::None,
        },
        Declaration::Class(decl) => {
            TargetNode::new(&decl.annotations, Kind::ClassDeclaration, decl.span)
        }
        Declaration::Interface(decl) => {
            TargetNode::new(&decl.annotations, Kind::InterfaceDeclaration, decl.span)
        }
        Declaration::Enum(decl) => {
            TargetNode::new(&decl.annotations, Kind::EnumDeclaration, decl.span)
        }
        Declaration::TypeBlock(decl) => {
            TargetNode::new(&decl.annotations, Kind::TypeDeclaration, decl.span)
        }
        Declaration::Namespace(decl) => {
            TargetNode::new(&decl.annotations, Kind::NamespaceDeclaration, decl.span)
        }
        Declaration::Annotation(decl) => {
            TargetNode::new(&decl.annotations, Kind::AnnotationDeclaration, decl.span)
        }
        Declaration::Macro(decl) => {
            TargetNode::new(&decl.annotations, Kind::MacroDeclaration, decl.span)
        }
        Declaration::DeclareGlobal(decl) => {
            TargetNode::new(&[], Kind::DeclareGlobalDeclaration, decl.span)
        }
    };
    target.syntax = TargetSyntax::Declaration(declaration);
    target
}

/// Builds the runtime target. The source slice may include pending macro
/// annotations, but a function's identifier slot is restricted to its syntax.
pub(crate) fn build_target_value(
    source: &SourceFile,
    module: ModuleId,
    target: &TargetNode<'_>,
    text_start: u32,
    text_end: u32,
) -> RuntimeValue {
    let start = (text_start as usize).min(source.text().len());
    let end = (text_end as usize).min(source.text().len()).max(start);
    let text = source.text().get(start..end).unwrap_or_default();
    let mut node = match target.syntax {
        TargetSyntax::Declaration(declaration) => crate::macro_ast::bridge_declaration(
            declaration,
            text.to_owned(),
            target.span,
            source,
            Some(module),
            start,
        )
        .unwrap_or_else(|| {
            AstNode::bridged_in_module(
                target.kind,
                text.to_owned(),
                target.span,
                source,
                Some(module),
            )
        }),
        TargetSyntax::Statement(statement) => crate::macro_ast::bridge_statement(
            statement,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::ClassMember(member) => crate::macro_ast::bridge_class_member(
            member,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::InterfaceMember(member) => crate::macro_ast::bridge_interface_member(
            member,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::Import(declaration) => crate::macro_ast::bridge_import(
            declaration,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::Export(declaration) => crate::macro_ast::bridge_export(
            declaration,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::ExportDefault(declaration) => crate::macro_ast::bridge_export_default(
            declaration,
            text.to_owned(),
            source,
            Some(module),
            start,
        ),
        TargetSyntax::None => AstNode::bridged_in_module(
            target.kind,
            text.to_owned(),
            target.span,
            source,
            Some(module),
        ),
    };
    if target.kind == Kind::FunctionDeclaration {
        if let Some(name) = target.function_identifier {
            let name_start = name.span.start as usize;
            let name_end = name.span.end as usize;
            if name_start >= start
                && name_end <= end
                && text.get(name_start - start..name_end - start).is_some()
            {
                node.set_function_identifier_slot(
                    name_start - start..name_end - start,
                    Some((name.name.clone(), name.span)),
                    source,
                );
            }
        } else if let Some(insertion) = anonymous_function_insertion(target.span, start, text) {
            node.set_function_identifier_slot(insertion..insertion, None, source);
        }
    }
    RuntimeValue::ast(node)
}

fn anonymous_function_insertion(span: Span, text_start: usize, text: &str) -> Option<usize> {
    let from = (span.start as usize).saturating_sub(text_start);
    let tokens = lex(span.source, text.get(from..)?).tokens;
    let mut tokens = tokens
        .iter()
        .skip_while(|token| token.kind != TokenKind::Keyword(Keyword::Function));
    let function = tokens.next()?;
    let end = tokens
        .next()
        .filter(|token| token.kind == TokenKind::Star)
        .map_or(function.span.end, |star| star.span.end);
    Some(from + end as usize)
}

/// Rendered macro output plus the multi-node fact needed for macro pipelines.
pub(crate) struct RenderedMacroResult {
    pub rendered: RenderedText,
    pub multi_node: bool,
}

/// Renders a macro return value according to TSP's four return conventions.
pub fn render_macro_result(
    target_val: &RuntimeValue,
    result: &RuntimeValue,
) -> Result<String, String> {
    render_macro_result_info(target_val, result).map(|result| result.rendered.text)
}

pub(crate) fn render_macro_result_info(
    target_val: &RuntimeValue,
    result: &RuntimeValue,
) -> Result<RenderedMacroResult, String> {
    let (rendered, multi_node) = match result {
        RuntimeValue::Undefined => (render_ast_value(target_val), false),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            let items = items.borrow();
            (
                RenderedText::join(items.iter().map(render_ast_value)),
                items.len() > 1,
            )
        }
        RuntimeValue::String(_) | RuntimeValue::Object(_) => (render_ast_value(result), false),
        other => {
            return Err(format!(
                "macro returned unsupported {} value",
                other.type_name()
            ))
        }
    };
    Ok(RenderedMacroResult {
        rendered,
        multi_node,
    })
}

fn render_ast_value(value: &RuntimeValue) -> RenderedText {
    if let Some(InternalState::QuoteSpread(inner)) = value.internal_state() {
        return render_ast_value(&inner);
    }
    match value {
        RuntimeValue::String(text) => text.clone().into(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            RenderedText::join(items.borrow().iter().map(render_ast_value))
        }
        _ => value.ast_handle().map_or_else(
            || value.stringify().into(),
            |node| node.borrow().render_fragment(),
        ),
    }
}
