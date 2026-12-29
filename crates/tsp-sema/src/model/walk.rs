//! Generic read-only AST walker backing [`super::SemanticModel`] position queries.
//!
//! This module adapts the canonical syntax visitor to the semantic model's
//! smaller hook surface. The adapter preserves the existing expression, type,
//! pattern, and module-request callbacks while delegating all recursion to
//! `tsp_syntax::visit`.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Expr, ExprKind, Pattern, SourceFile, TypeKind, TypeNode};
use tsp_syntax::visit::{self, Visitor};

pub(crate) trait AstVisitor {
    fn expr(&mut self, _expr: &Expr) {}
    fn ty(&mut self, _ty: &TypeNode) {}
    fn pattern(&mut self, _pattern: &Pattern) {}
    /// Reports a module specifier referenced by an import/export declaration,
    /// a dynamic `import(...)` expression, or a `typeof import(...)` type.
    fn module_request(&mut self, _source: &str, _span: Span) {}
}

struct Adapter<'v, V> {
    visitor: &'v mut V,
}

impl<'a, 'v, V: AstVisitor> Visitor<'a> for Adapter<'v, V> {
    fn visit_module_item(&mut self, item: &'a tsp_syntax::ast::ModuleItem) {
        match item {
            tsp_syntax::ast::ModuleItem::Import(import) => {
                self.visitor.module_request(&import.source, import.span);
            }
            tsp_syntax::ast::ModuleItem::Export(export) => match &export.kind {
                tsp_syntax::ast::ExportKind::Named(_, Some(source))
                | tsp_syntax::ast::ExportKind::All(_, source) => {
                    self.visitor.module_request(source, export.span);
                }
                tsp_syntax::ast::ExportKind::Named(_, None) => {}
            },
            tsp_syntax::ast::ModuleItem::ExportDefault(_)
            | tsp_syntax::ast::ModuleItem::Statement(_) => {}
        }
        visit::walk_module_item(self, item);
    }

    fn visit_namespace_item(&mut self, item: &'a tsp_syntax::ast::NamespaceItem) {
        match item {
            tsp_syntax::ast::NamespaceItem::Import(import) => {
                self.visitor.module_request(&import.source, import.span);
            }
            tsp_syntax::ast::NamespaceItem::Export(export) => match &export.kind {
                tsp_syntax::ast::ExportKind::Named(_, Some(source))
                | tsp_syntax::ast::ExportKind::All(_, source) => {
                    self.visitor.module_request(source, export.span);
                }
                tsp_syntax::ast::ExportKind::Named(_, None) => {}
            },
            tsp_syntax::ast::NamespaceItem::Statement(_) => {}
        }
        visit::walk_namespace_item(self, item);
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.visitor.expr(expr);
        if let ExprKind::Import(source) = &expr.kind {
            self.visitor.module_request(source, expr.span);
        }
        visit::walk_expr(self, expr);
    }

    fn visit_type_node(&mut self, ty: &'a TypeNode) {
        self.visitor.ty(ty);
        if let TypeKind::TypeQuery(tsp_syntax::ast::TypeQuery::Import(source)) = &ty.kind {
            self.visitor.module_request(source, ty.span);
        }
        visit::walk_type_node(self, ty);
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        self.visitor.pattern(pattern);
        visit::walk_pattern(self, pattern);
    }
}

pub(crate) fn walk_source_file<V: AstVisitor>(visitor: &mut V, file: &SourceFile) {
    let mut adapter = Adapter { visitor };
    adapter.visit_source_file(file);
}
