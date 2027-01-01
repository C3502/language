//! AST span collection used to build selection-range chains.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ClassMember, Declaration, Expr, ExprKind, InterfaceMember, ModuleItem, NamespaceItem,
    SourceFile, Statement, StmtKind,
};
use tsp_syntax::visit::{self, Visitor};

pub(super) fn collect_module_spans(ast: &SourceFile, out: &mut Vec<Span>) {
    let mut visitor = SelectionVisitor { out };
    visitor.visit_source_file(ast);
}

struct SelectionVisitor<'a> {
    out: &'a mut Vec<Span>,
}

impl<'a> Visitor<'a> for SelectionVisitor<'a> {
    fn visit_source_file(&mut self, file: &'a SourceFile) {
        self.out.push(file.span);
        for item in &file.items {
            self.visit_module_item(item);
        }
    }

    fn visit_module_item(&mut self, item: &'a ModuleItem) {
        match item {
            ModuleItem::Import(item) => self.out.push(item.span),
            ModuleItem::Export(item) => {
                self.out.push(item.span);
                match &item.kind {
                    tsp_syntax::ast::ExportKind::Named(specifiers, source) => {
                        for specifier in specifiers {
                            self.out.push(specifier.span);
                            self.out.push(specifier.name.span);
                            if let Some(alias) = &specifier.alias {
                                self.out.push(alias.span);
                            }
                        }
                        if source.is_some() {
                            self.out.push(item.span);
                        }
                    }
                    tsp_syntax::ast::ExportKind::All(alias, _) => {
                        if let Some(alias) = alias {
                            self.out.push(alias.span);
                        }
                    }
                }
            }
            ModuleItem::ExportDefault(item) => {
                self.out.push(item.span);
                self.visit_expr(&item.expr);
            }
            ModuleItem::Statement(statement) => self.visit_statement(statement),
        }
    }

    fn visit_statement(&mut self, statement: &'a Statement) {
        self.out.push(statement.span);
        match &statement.kind {
            StmtKind::Variable(item) => self.out.push(item.span),
            StmtKind::TypeAlias(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
            }
            StmtKind::Try(item) => {
                self.out.push(item.span);
                self.visit_block(&item.body);
                for catch in &item.catches {
                    self.out.push(catch.span);
                    if let Some(pattern) = catch.pattern() {
                        self.out.push(pattern.span);
                    }
                    if let Some(effect) = catch.effect() {
                        self.out.push(effect.effect_type.span);
                        self.out.push(effect.operation.span);
                        for arg in &effect.args {
                            self.out.push(arg.span);
                        }
                        self.out.push(effect.resume.span);
                    }
                    if let Some(guard) = &catch.guard {
                        self.visit_expr(guard);
                    }
                    self.visit_block(&catch.body);
                }
                if let Some(finally) = &item.finally {
                    self.visit_block(finally);
                }
                return;
            }
            _ => {}
        }
        visit::walk_statement(self, statement);
    }

    fn visit_block(&mut self, block: &'a tsp_syntax::ast::BlockStmt) {
        self.out.push(block.span);
        visit::walk_block(self, block);
    }

    fn visit_declaration(&mut self, declaration: &'a Declaration) {
        match declaration {
            Declaration::Class(item) => {
                self.out.push(item.span);
                if let Some(name) = &item.name {
                    self.out.push(name.span);
                }
            }
            Declaration::Interface(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
            }
            Declaration::Effect(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
                for operation in &item.operations {
                    self.out.push(operation.span);
                    self.out.push(operation.name.span);
                }
            }
            Declaration::Enum(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
            }
            Declaration::TypeBlock(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
                self.out.push(item.block.span);
            }
            Declaration::Function(item) => {
                self.out.push(item.span);
                if let Some(name) = &item.name {
                    self.out.push(name.span);
                }
                for param in &item.params {
                    self.out.push(param.span);
                }
            }
            Declaration::Namespace(item) => {
                self.out.push(item.span);
                for part in &item.name.parts {
                    self.out.push(part.span);
                }
            }
            Declaration::Annotation(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
            }
            Declaration::Macro(item) => {
                self.out.push(item.span);
                self.out.push(item.name.span);
                for param in &item.params {
                    self.out.push(param.span);
                }
            }
            Declaration::DeclareGlobal(item) => self.out.push(item.span),
        }
        visit::walk_declaration(self, declaration);
    }

    fn visit_class_member(&mut self, member: &'a ClassMember) {
        match member {
            ClassMember::Field { span, name, .. } => {
                self.out.push(*span);
                self.out.push(name.span);
            }
            ClassMember::Method {
                span, name, params, ..
            } => {
                self.out.push(*span);
                self.out.push(name.span);
                for param in params {
                    self.out.push(param.span);
                }
            }
            ClassMember::Getter { span, name, .. } => {
                self.out.push(*span);
                self.out.push(name.span);
            }
            ClassMember::Setter {
                span, name, param, ..
            } => {
                self.out.push(*span);
                self.out.push(name.span);
                self.out.push(param.span);
            }
            ClassMember::Constructor { span, params, .. } => {
                self.out.push(*span);
                for param in params {
                    self.out.push(param.span);
                }
            }
            ClassMember::StaticBlock { span, .. } => self.out.push(*span),
        }
        visit::walk_class_member(self, member);
    }

    fn visit_interface_member(&mut self, member: &'a InterfaceMember) {
        match member {
            InterfaceMember::Field { name, span, .. } => {
                self.out.push(*span);
                self.out.push(name.span);
            }
            InterfaceMember::Method {
                span, name, params, ..
            } => {
                self.out.push(*span);
                self.out.push(name.span);
                for param in params {
                    self.out.push(param.span);
                }
            }
            InterfaceMember::Getter { span, name, .. } => {
                self.out.push(*span);
                self.out.push(name.span);
            }
            InterfaceMember::Setter {
                span, name, param, ..
            } => {
                self.out.push(*span);
                self.out.push(name.span);
                self.out.push(param.span);
            }
            InterfaceMember::CallSignature { span, params, .. }
            | InterfaceMember::ConstructSignature { span, params, .. } => {
                self.out.push(*span);
                for param in params {
                    self.out.push(param.span);
                }
            }
        }
        visit::walk_interface_member(self, member);
    }

    fn visit_namespace_item(&mut self, item: &'a NamespaceItem) {
        match item {
            NamespaceItem::Import(item) => self.out.push(item.span),
            NamespaceItem::Export(item) => self.out.push(item.span),
            NamespaceItem::Statement(item) => self.visit_statement(item),
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        self.out.push(expr.span);
        match &expr.kind {
            ExprKind::Member {
                property, object, ..
            } => {
                self.out.push(property.span);
                self.visit_expr(object);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.visit_expr(callee);
                for argument in args {
                    self.out.push(argument.span);
                    self.visit_expr(&argument.expr);
                }
                if let Some(closure) = trailing_closure {
                    self.visit_block(closure);
                }
            }
            ExprKind::Match(item) => {
                self.visit_expr(&item.scrutinee);
                for arm in &item.arms {
                    self.out.push(arm.span);
                    if let Some(guard) = &arm.guard {
                        self.visit_expr(guard);
                    }
                    match &arm.body {
                        tsp_syntax::ast::MatchArmBody::Block(block) => self.visit_block(block),
                        tsp_syntax::ast::MatchArmBody::Expr(expr) => self.visit_expr(expr),
                    }
                }
            }
            _ => visit::walk_expr(self, expr),
        }
    }

    fn visit_param(&mut self, _param: &'a tsp_syntax::ast::Parameter) {}
    fn visit_pattern(&mut self, _pattern: &'a tsp_syntax::ast::Pattern) {}
    fn visit_binding_pattern(&mut self, _pattern: &'a tsp_syntax::ast::BindingPattern) {}
    fn visit_type_node(&mut self, _node: &'a tsp_syntax::ast::TypeNode) {}
    fn visit_type_block_member(&mut self, _member: &'a tsp_syntax::ast::TypeBlockItem) {}
    fn visit_decorator(&mut self, _decorator: &'a tsp_syntax::ast::Annotation) {}
    fn visit_ident(&mut self, _ident: &'a tsp_syntax::ast::Ident) {}
}
