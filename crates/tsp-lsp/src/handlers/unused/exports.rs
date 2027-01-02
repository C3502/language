use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_sema::SemanticModel;
use tsp_syntax::ast::{Declaration, ExportKind, ModuleItem, NamespaceItem, Statement, StmtKind};

use super::imports::joined_namespace;
use super::symbol_is_exported;
use crate::handlers::ast_index::binding_idents;

pub(super) struct ScopeExportedCollector<'a> {
    model: &'a SemanticModel,
    pub(super) ambient_spans: Vec<Span>,
    pub(super) exported_spans: HashSet<Span>,
    pub(super) local_export_names: HashMap<String, HashSet<String>>,
}

impl<'a> ScopeExportedCollector<'a> {
    pub(super) fn new(model: &'a SemanticModel) -> Self {
        Self {
            model,
            ambient_spans: Vec::new(),
            exported_spans: HashSet::new(),
            local_export_names: HashMap::new(),
        }
    }

    pub(super) fn collect_module_items(
        &mut self,
        items: &[ModuleItem],
        namespace: &str,
        exported: bool,
    ) {
        for item in items {
            match item {
                ModuleItem::Import(_) => {}
                ModuleItem::Export(declaration) => {
                    self.collect_export(&declaration.kind, namespace);
                }
                ModuleItem::ExportDefault(_) => {}
                ModuleItem::Statement(statement) => {
                    self.collect_statement(statement, namespace, exported, false);
                }
            }
        }
    }

    fn collect_namespace_items(
        &mut self,
        items: &[NamespaceItem],
        namespace: &str,
        exported: bool,
        ambient: bool,
    ) {
        for item in items {
            match item {
                NamespaceItem::Import(_) => {}
                NamespaceItem::Export(declaration) => {
                    self.collect_export(&declaration.kind, namespace);
                }
                NamespaceItem::Statement(statement) => {
                    self.collect_statement(statement, namespace, exported, ambient);
                }
            }
        }
    }

    fn collect_export(&mut self, kind: &ExportKind, namespace: &str) {
        if let ExportKind::Named(specifiers, None) = kind {
            let names = self
                .local_export_names
                .entry(namespace.to_string())
                .or_default();
            for specifier in specifiers {
                names.insert(specifier.name.name.clone());
            }
        }
    }

    fn collect_statement(
        &mut self,
        statement: &Statement,
        namespace: &str,
        exported_context: bool,
        ambient: bool,
    ) {
        match &statement.kind {
            StmtKind::Decl(declaration) => {
                self.collect_declaration(declaration, namespace, exported_context, ambient);
            }
            StmtKind::TypeAlias(alias) => {
                if ambient || exported_context || alias.is_export {
                    self.exported_spans.insert(alias.name.span);
                }
            }
            StmtKind::Variable(variable) => {
                if ambient || exported_context || variable.is_export {
                    self.exported_spans.extend(
                        binding_idents(&variable.pattern)
                            .into_iter()
                            .map(|ident| ident.span),
                    );
                }
            }
            StmtKind::Block(block) => {
                for statement in &block.statements {
                    self.collect_statement(statement, namespace, false, ambient);
                }
            }
            StmtKind::If(if_stmt) => {
                self.collect_statement(&if_stmt.then_branch, namespace, false, ambient);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.collect_statement(else_branch, namespace, false, ambient);
                }
            }
            StmtKind::While(while_stmt) => {
                self.collect_statement(&while_stmt.body, namespace, false, ambient);
            }
            StmtKind::DoWhile(do_while) => {
                self.collect_statement(&do_while.body, namespace, false, ambient);
            }
            StmtKind::For(for_stmt) => {
                self.collect_statement(&for_stmt.body, namespace, false, ambient);
            }
            StmtKind::ForIn(for_in) => {
                self.collect_statement(&for_in.body, namespace, false, ambient);
            }
            StmtKind::ForOf(for_of) => {
                self.collect_statement(&for_of.body, namespace, false, ambient);
            }
            StmtKind::Try(try_stmt) => {
                for statement in &try_stmt.body.statements {
                    self.collect_statement(statement, namespace, false, ambient);
                }
                for catch in &try_stmt.catches {
                    for statement in &catch.body.statements {
                        self.collect_statement(statement, namespace, false, ambient);
                    }
                }
                if let Some(finally) = &try_stmt.finally {
                    for statement in &finally.statements {
                        self.collect_statement(statement, namespace, false, ambient);
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_declaration(
        &mut self,
        declaration: &Declaration,
        namespace: &str,
        exported_context: bool,
        ambient: bool,
    ) {
        match declaration {
            Declaration::Namespace(item) => {
                let own_exported = ambient
                    || item.is_export
                    || item
                        .name
                        .parts
                        .first()
                        .is_some_and(|part| symbol_is_exported(self.model, part.span));
                if own_exported {
                    if let Some(first) = item.name.parts.first() {
                        self.exported_spans.insert(first.span);
                    }
                }
                let child = joined_namespace(namespace, &item.name);
                self.collect_namespace_items(&item.items, &child, false, ambient);
            }
            Declaration::DeclareGlobal(global) => {
                self.ambient_spans.push(global.span);
            }
            Declaration::Class(item) => {
                if ambient
                    || exported_context
                    || item.export != tsp_syntax::ast::ExportModifier::None
                {
                    if let Some(name) = &item.name {
                        self.exported_spans.insert(name.span);
                    }
                }
            }
            Declaration::Function(item) => {
                if ambient
                    || exported_context
                    || item.export != tsp_syntax::ast::ExportModifier::None
                {
                    if let Some(name) = &item.name {
                        self.exported_spans.insert(name.span);
                    }
                }
            }
            Declaration::Interface(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Effect(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Enum(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::TypeBlock(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Annotation(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
            Declaration::Macro(item) => {
                if ambient || exported_context || item.is_export {
                    self.exported_spans.insert(item.name.span);
                }
            }
        }
    }
}
