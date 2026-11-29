use crate::ast::{QuoteNode, SourceFile, Statement, StatementKind};
use crate::diagnostic::Diagnostic;
use crate::parser::parse_syntax;
use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AstParseCategory {
    SourceFile,
    Quote(crate::ast::QuoteCategory),
}

pub(crate) fn parse_ast_node(
    source: &str,
    category_name: &str,
    span: Span,
    mut report: impl FnMut(Diagnostic),
) -> Option<crate::ast::QuoteNode> {
    let category = match categorize(category_name) {
        Ok(category) => category,
        Err(message) => {
            report(Diagnostic::error_with_code(
                span,
                "macro-argument-type",
                message,
            ));
            return None;
        }
    };
    let source_file = match parse_syntax(source) {
        Ok(source_file) => source_file,
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                report(diagnostic.with_code("ast-parse"));
            }
            return None;
        }
    };
    parse_from_source_file(source_file, category, span, report)
}

fn categorize(name: &str) -> Result<AstParseCategory, String> {
    if matches!(name, "SourceFile" | "SourceFileNode") {
        return Ok(AstParseCategory::SourceFile);
    }

    let category = crate::parser::quote_category_for_name(name);
    if category == crate::ast::QuoteCategory::Generic {
        return Err(format!("`{name}` is not a supported AST parse category"));
    }
    Ok(AstParseCategory::Quote(category))
}

fn parse_from_source_file(
    source_file: SourceFile,
    category: AstParseCategory,
    span: Span,
    mut report: impl FnMut(Diagnostic),
) -> Option<crate::ast::QuoteNode> {
    match category {
        AstParseCategory::SourceFile => Some(QuoteNode::SourceFile(Box::new(source_file))),
        AstParseCategory::Quote(category) => {
            if category_accepts_source_file(&category) {
                return Some(QuoteNode::SourceFile(Box::new(source_file)));
            }

            if source_file.statements.len() != 1 {
                report(Diagnostic::error_with_code(
                    span,
                    "ast-parse-category",
                    format!(
                        "expected exactly one {} in the parsed source",
                        category_name(&category)
                    ),
                ));
                return None;
            }
            let statement = source_file.statements.into_iter().next()?;
            parse_statement_as(statement, category, span, &mut report)
        }
    }
}

fn category_accepts_source_file(category: &crate::ast::QuoteCategory) -> bool {
    matches!(
        category,
        crate::ast::QuoteCategory::ImportDeclaration | crate::ast::QuoteCategory::ExportDeclaration
    )
}

fn parse_statement_as(
    statement: Statement,
    category: crate::ast::QuoteCategory,
    span: Span,
    report: &mut impl FnMut(Diagnostic),
) -> Option<QuoteNode> {
    let accepted = matches!(
        (&category, &statement.kind),
        (
            crate::ast::QuoteCategory::ClassDeclaration,
            StatementKind::Class(_)
        ) | (
            crate::ast::QuoteCategory::FunctionDeclaration,
            StatementKind::Function(_)
        ) | (
            crate::ast::QuoteCategory::InterfaceDeclaration,
            StatementKind::Interface(_)
        ) | (
            crate::ast::QuoteCategory::EnumDeclaration,
            StatementKind::Enum(_)
        ) | (
            crate::ast::QuoteCategory::TypeAliasDeclaration,
            StatementKind::TypeAlias(_)
        ) | (
            crate::ast::QuoteCategory::NamespaceDeclaration,
            StatementKind::Namespace(_)
        ) | (
            crate::ast::QuoteCategory::AnnotationDeclaration,
            StatementKind::Annotation(_)
        ) | (
            crate::ast::QuoteCategory::MacroDeclaration,
            StatementKind::Macro(_)
        ) | (crate::ast::QuoteCategory::Statement, _)
            | (crate::ast::QuoteCategory::Declaration, _)
            | (
                crate::ast::QuoteCategory::ImportDeclaration,
                StatementKind::Import(_)
            )
            | (
                crate::ast::QuoteCategory::ExportDeclaration,
                StatementKind::Export(_)
            )
    );

    if !accepted
        || (category == crate::ast::QuoteCategory::Declaration && !is_declaration(&statement.kind))
    {
        report(Diagnostic::error_with_code(
            span,
            "ast-parse-category",
            format!(
                "parsed source does not contain the expected `{}` AST category",
                category_name(&category)
            ),
        ));
        return None;
    }
    Some(QuoteNode::Statement(Box::new(statement)))
}

fn is_declaration(kind: &StatementKind) -> bool {
    matches!(
        kind,
        StatementKind::Import(_)
            | StatementKind::Export(_)
            | StatementKind::Function(_)
            | StatementKind::Class(_)
            | StatementKind::Enum(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Namespace(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
    )
}

fn category_name(category: &crate::ast::QuoteCategory) -> &'static str {
    match category {
        crate::ast::QuoteCategory::TypeNode => "TypeNode",
        crate::ast::QuoteCategory::ClassDeclaration => "ClassDeclaration",
        crate::ast::QuoteCategory::FunctionDeclaration => "FunctionDeclaration",
        crate::ast::QuoteCategory::InterfaceDeclaration => "InterfaceDeclaration",
        crate::ast::QuoteCategory::EnumDeclaration => "EnumDeclaration",
        crate::ast::QuoteCategory::TypeAliasDeclaration => "TypeAliasDeclaration",
        crate::ast::QuoteCategory::NamespaceDeclaration => "NamespaceDeclaration",
        crate::ast::QuoteCategory::AnnotationDeclaration => "AnnotationDeclaration",
        crate::ast::QuoteCategory::MacroDeclaration => "MacroDeclaration",
        crate::ast::QuoteCategory::ImportDeclaration => "ImportDeclaration",
        crate::ast::QuoteCategory::ExportDeclaration => "ExportDeclaration",
        crate::ast::QuoteCategory::Expression => "Expression",
        crate::ast::QuoteCategory::Statement => "Statement",
        crate::ast::QuoteCategory::Declaration => "Declaration",
        crate::ast::QuoteCategory::Pattern => "Pattern",
        crate::ast::QuoteCategory::Identifier => "Identifier",
        crate::ast::QuoteCategory::Annotation => "Annotation",
        crate::ast::QuoteCategory::Generic => "AST",
    }
}
