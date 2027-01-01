//! AST node <-> [`RuntimeValue`] bridging and macro result rendering.

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;
use tsp_syntax::ast::{
    Annotation, ClassMember, Declaration, ExportDeclaration, ExportDefaultDeclaration, Ident,
    ImportDeclaration, InterfaceMember, Statement,
};
use tsp_syntax::{lex, Keyword, TokenKind};

use crate::eval::value::InternalState;
use crate::macro_ast::{AstNodeKind as Kind, RenderedText};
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
    Declaration(&'a Declaration),
    Statement(&'a Statement),
    ClassMember(&'a ClassMember),
    InterfaceMember(&'a InterfaceMember),
    Import(&'a ImportDeclaration),
    Export(&'a ExportDeclaration),
    ExportDefault(&'a ExportDefaultDeclaration),
}

pub(crate) fn statement_target(statement: &Statement) -> TargetNode<'_> {
    if let tsp_syntax::ast::StmtKind::Decl(declaration) = &statement.kind {
        return declaration_target(declaration);
    }
    TargetNode {
        annotations: &statement.annotations,
        kind: crate::macro_ast::statement_kind(&statement.kind),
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
    let (annotations, span) = match member {
        InterfaceMember::Field {
            annotations, span, ..
        }
        | InterfaceMember::Method {
            annotations, span, ..
        }
        | InterfaceMember::Getter {
            annotations, span, ..
        }
        | InterfaceMember::Setter {
            annotations, span, ..
        }
        | InterfaceMember::CallSignature {
            annotations, span, ..
        }
        | InterfaceMember::ConstructSignature {
            annotations, span, ..
        } => (annotations, span),
    };
    TargetNode {
        annotations,
        kind: crate::macro_ast::interface_member_kind(member),
        span: *span,
        function_identifier: None,
        syntax: TargetSyntax::InterfaceMember(member),
    }
}

pub(crate) fn class_member_target(member: &ClassMember) -> Option<TargetNode<'_>> {
    let kind = crate::macro_ast::class_member_kind(member)?;
    let (annotations, span) = match member {
        ClassMember::Field {
            annotations, span, ..
        }
        | ClassMember::Method {
            annotations, span, ..
        }
        | ClassMember::Getter {
            annotations, span, ..
        }
        | ClassMember::Setter {
            annotations, span, ..
        }
        | ClassMember::Constructor {
            annotations, span, ..
        } => (annotations, span),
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
    let (annotations, span, function_identifier) = match declaration {
        Declaration::Function(decl) => (&decl.annotations[..], decl.span, decl.name.as_ref()),
        Declaration::Class(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Interface(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Effect(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Enum(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::TypeBlock(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Namespace(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Annotation(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::Macro(decl) => (&decl.annotations[..], decl.span, None),
        Declaration::DeclareGlobal(decl) => (&[][..], decl.span, None),
    };
    TargetNode {
        annotations,
        kind: crate::macro_ast::declaration_kind(declaration),
        span,
        function_identifier,
        syntax: TargetSyntax::Declaration(declaration),
    }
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
        ),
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
