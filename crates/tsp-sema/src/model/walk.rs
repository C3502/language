//! Generic read-only AST walker backing [`super::SemanticModel`] position queries.
//!
//! The walk calls a small [`AstVisitor`] hook before descending into every
//! expression, type node, and pattern. It never mutates the tree and does not
//! consult semantic tables; visitors decide which spans are interesting.
//!
//! This module owns module items, statements, blocks, and shared hooks;
//! [`declarations`] handles classes, interfaces, enums, and functions,
//! [`types`] handles type nodes and patterns, and [`expr`] handles expressions.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    Annotation, BlockStmt, ExportDeclaration, ExportKind, Expr, ForTarget, ModuleItem, Parameter,
    Pattern, SourceFile, Statement, StmtKind, TypeAliasStmt, TypeNode, TypeParameter,
};

pub(crate) use declarations::walk_declaration;
pub(crate) use expr::walk_expr;
pub(crate) use types::{walk_pattern, walk_type};

pub(crate) mod declarations;
pub(crate) mod expr;
pub(crate) mod types;

pub(crate) trait AstVisitor {
    fn expr(&mut self, _expr: &Expr) {}
    fn ty(&mut self, _ty: &TypeNode) {}
    fn pattern(&mut self, _pattern: &Pattern) {}
    /// Reports a module specifier referenced by an import/export declaration,
    /// a dynamic `import(...)` expression, or a `typeof import(...)` type.
    fn module_request(&mut self, _source: &str, _span: Span) {}
}

pub(crate) fn walk_source_file<V: AstVisitor>(visitor: &mut V, file: &SourceFile) {
    walk_module_items(visitor, &file.items);
}

fn walk_module_items<V: AstVisitor>(visitor: &mut V, items: &[ModuleItem]) {
    for item in items {
        match item {
            ModuleItem::Import(import) => {
                visitor.module_request(&import.source, import.span);
                walk_annotations(visitor, &import.annotations);
            }
            ModuleItem::Export(export) => walk_export_declaration(visitor, export),
            ModuleItem::ExportDefault(default) => {
                walk_annotations(visitor, &default.annotations);
                walk_expr(visitor, &default.expr);
            }
            ModuleItem::Statement(statement) => walk_statement(visitor, statement),
        }
    }
}

/// Reports the module specifier of an `export ... from` declaration, if any.
pub(crate) fn walk_export_declaration<V: AstVisitor>(
    visitor: &mut V,
    declaration: &ExportDeclaration,
) {
    match &declaration.kind {
        ExportKind::Named(_, Some(source)) | ExportKind::All(_, source) => {
            visitor.module_request(source, declaration.span);
        }
        ExportKind::Named(_, None) => {}
    }
    walk_annotations(visitor, &declaration.annotations);
}

pub(crate) fn walk_annotations<V: AstVisitor>(visitor: &mut V, annotations: &[Annotation]) {
    for annotation in annotations {
        if let Some(arguments) = &annotation.arguments {
            for argument in arguments {
                walk_expr(visitor, &argument.expr);
            }
        }
    }
}

pub(crate) fn walk_block<V: AstVisitor>(visitor: &mut V, block: &BlockStmt) {
    for statement in &block.statements {
        walk_statement(visitor, statement);
    }
}

pub(crate) fn walk_statement<V: AstVisitor>(visitor: &mut V, statement: &Statement) {
    walk_annotations(visitor, &statement.annotations);
    match &statement.kind {
        StmtKind::Block(block) => walk_block(visitor, block),
        StmtKind::Variable(variable) => {
            if let Some(ty) = &variable.ty {
                walk_type(visitor, ty);
            }
            if let Some(default) = &variable.default {
                walk_expr(visitor, default);
            }
        }
        StmtKind::TypeAlias(alias) => walk_type_alias(visitor, alias),
        StmtKind::If(if_stmt) => {
            walk_expr(visitor, &if_stmt.condition);
            walk_statement(visitor, &if_stmt.then_branch);
            if let Some(else_branch) = &if_stmt.else_branch {
                walk_statement(visitor, else_branch);
            }
        }
        StmtKind::While(while_stmt) => {
            walk_expr(visitor, &while_stmt.condition);
            walk_statement(visitor, &while_stmt.body);
        }
        StmtKind::DoWhile(do_while) => {
            walk_statement(visitor, &do_while.body);
            walk_expr(visitor, &do_while.condition);
        }
        StmtKind::For(for_stmt) => {
            if let Some(init) = &for_stmt.init {
                walk_for_target(visitor, init);
            }
            if let Some(condition) = &for_stmt.condition {
                walk_expr(visitor, condition);
            }
            if let Some(update) = &for_stmt.update {
                walk_expr(visitor, update);
            }
            walk_statement(visitor, &for_stmt.body);
        }
        StmtKind::ForIn(for_in) => {
            walk_for_target(visitor, &for_in.target);
            walk_expr(visitor, &for_in.iterable);
            walk_statement(visitor, &for_in.body);
        }
        StmtKind::ForOf(for_of) => {
            walk_for_target(visitor, &for_of.target);
            walk_expr(visitor, &for_of.iterable);
            walk_statement(visitor, &for_of.body);
        }
        StmtKind::Return(return_stmt) => match &return_stmt.value {
            Some(tsp_syntax::ast::ReturnValue::Expr(expr)) => walk_expr(visitor, expr),
            Some(tsp_syntax::ast::ReturnValue::Type(ty)) => walk_type(visitor, ty),
            None => {}
        },
        StmtKind::Break(_) | StmtKind::Continue(_) => {}
        StmtKind::Try(try_stmt) => {
            walk_block(visitor, &try_stmt.body);
            for catch in &try_stmt.catches {
                if let Some(pattern) = &catch.pattern {
                    walk_pattern(visitor, pattern);
                }
                if let Some(guard) = &catch.guard {
                    walk_expr(visitor, guard);
                }
                walk_block(visitor, &catch.body);
            }
            if let Some(finally) = &try_stmt.finally {
                walk_block(visitor, finally);
            }
        }
        StmtKind::Expr { expr, .. } => walk_expr(visitor, expr),
        StmtKind::Decl(declaration) => walk_declaration(visitor, declaration),
    }
}

fn walk_for_target<V: AstVisitor>(visitor: &mut V, target: &ForTarget) {
    match target {
        ForTarget::Variable(variable) => {
            if let Some(ty) = &variable.ty {
                walk_type(visitor, ty);
            }
            if let Some(default) = &variable.default {
                walk_expr(visitor, default);
            }
        }
        ForTarget::Expr(expr) => walk_expr(visitor, expr),
    }
}

pub(crate) fn walk_type_alias<V: AstVisitor>(visitor: &mut V, alias: &TypeAliasStmt) {
    for param in &alias.type_params {
        walk_type_param(visitor, param);
    }
    walk_type(visitor, &alias.ty);
}

pub(crate) fn walk_type_param<V: AstVisitor>(visitor: &mut V, param: &TypeParameter) {
    if let Some(constraint) = &param.constraint {
        walk_type(visitor, constraint);
    }
    if let Some(default) = &param.default {
        walk_type(visitor, default);
    }
}

pub(crate) fn walk_params<V: AstVisitor>(visitor: &mut V, params: &[Parameter]) {
    for param in params {
        walk_annotations(visitor, &param.annotations);
        if let Some(ty) = &param.ty {
            walk_type(visitor, ty);
        }
        if let Some(default) = &param.default {
            walk_expr(visitor, default);
        }
    }
}
