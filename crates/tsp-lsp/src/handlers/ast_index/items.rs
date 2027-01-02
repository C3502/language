//! Walking for functions, namespaces, annotations, macros, and type aliases.

use tsp_syntax::ast::{
    ExportKind, FunctionDeclaration, MacroDeclaration, NamespaceDeclaration, NamespaceItem, NodeId,
    Parameter, TypeBlockItem, TypeDeclaration, TypeParameter,
};

use super::walker::Walker;
use super::{binding_idents, type_parameter_display, DeclEntry, DeclKind, ImportSite, OwnerInfo};

impl<'a> Walker<'a> {
    pub(super) fn type_alias(
        &mut self,
        alias: &'a tsp_syntax::ast::TypeAliasStmt,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(alias.span, &alias.type_params);
        self.decls.push(DeclEntry {
            name: alias.name.name.clone(),
            name_span: alias.name.span,
            full_span: alias.span,
            node: None,
            owner: owner.clone(),
            kind: DeclKind::TypeAlias(alias),
        });
        let owner_display = type_parameter_display(&alias.name.name, &alias.type_params);
        for param in &alias.type_params {
            self.record_type_parameter(param, &owner_display);
        }
        self.ty(&alias.ty);
    }

    pub(super) fn type_block(
        &mut self,
        declaration: &'a TypeDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(declaration.span, &declaration.type_params);
        self.decls.push(DeclEntry {
            name: declaration.name.name.clone(),
            name_span: declaration.name.span,
            full_span: declaration.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::TypeBlock(declaration),
        });
        let display = type_parameter_display(&declaration.name.name, &declaration.type_params);
        for param in &declaration.type_params {
            self.record_type_parameter(param, &display);
        }
        if let Some(ty) = &declaration.ty {
            self.ty(ty);
        }
        for item in &declaration.block.items {
            match item {
                TypeBlockItem::TypeAlias(alias) => self.type_alias(alias, owner),
                TypeBlockItem::Return(return_stmt) => {
                    if let Some(value) = &return_stmt.value {
                        match value {
                            tsp_syntax::ast::ReturnValue::Expr(expr) => self.expr(expr),
                            tsp_syntax::ast::ReturnValue::Type(ty) => self.ty(ty),
                        }
                    }
                }
                TypeBlockItem::Match(type_match) => self.type_match(type_match),
            }
        }
    }

    pub(super) fn function(
        &mut self,
        function: &'a FunctionDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(function.span, &function.type_params);
        let name = function
            .name
            .as_ref()
            .map(|name| name.name.clone())
            .unwrap_or_else(|| "default".to_string());
        let name_span = function
            .name
            .as_ref()
            .map(|name| name.span)
            .unwrap_or(function.span);
        self.decls.push(DeclEntry {
            name: name.clone(),
            name_span,
            full_span: function.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Function(function),
        });
        let display = type_parameter_display(&name, &function.type_params);
        for param in &function.type_params {
            self.record_type_parameter(param, &display);
        }
        for param in &function.params {
            self.parameter(param);
        }
        if let Some(return_type) = &function.return_type {
            self.ty(return_type);
        }
        for ty in &function.with_effects {
            self.ty(ty);
        }
        if let Some(body) = &function.body {
            self.block(body);
        }
    }

    pub(super) fn namespace(&mut self, namespace: &'a NamespaceDeclaration, node: Option<NodeId>) {
        let dotted: Vec<&str> = namespace
            .name
            .parts
            .iter()
            .map(|part| part.name.as_str())
            .collect();
        let full = if self.namespace_path.is_empty() {
            dotted.join(".")
        } else {
            let mut prefix = self.namespace_path.clone();
            prefix.extend(dotted.iter().map(|part| part.to_string()));
            prefix.join(".")
        };
        let name_span = namespace
            .name
            .parts
            .first()
            .map(|part| part.span)
            .unwrap_or(namespace.span);
        self.decls.push(DeclEntry {
            name: full.clone(),
            name_span,
            full_span: namespace.span,
            node,
            owner: OwnerInfo::none(),
            kind: DeclKind::Namespace(namespace),
        });
        let saved = self.namespace_path.clone();
        self.namespace_path = full.split('.').map(str::to_string).collect();
        let owner = OwnerInfo::namespace(full);
        for item in &namespace.items {
            match item {
                NamespaceItem::Import(declaration) => self.import_declaration(declaration),
                NamespaceItem::Export(declaration) => match &declaration.kind {
                    ExportKind::Named(specifiers, Some(source)) => {
                        self.push_module_specifier(declaration.source_span, source);
                        for specifier in specifiers {
                            self.imports.push(ImportSite {
                                source,
                                decl_span: declaration.span,
                                specifier,
                            });
                        }
                    }
                    ExportKind::Named(_, None) => {}
                    ExportKind::All(_, source) => {
                        self.push_module_specifier(declaration.source_span, source);
                    }
                },
                NamespaceItem::Statement(statement) => {
                    self.statement(statement, &owner, false);
                }
            }
        }
        self.namespace_path = saved;
    }

    pub(super) fn annotation(
        &mut self,
        annotation: &'a tsp_syntax::ast::AnnotationDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.decls.push(DeclEntry {
            name: annotation.name.name.clone(),
            name_span: annotation.name.span,
            full_span: annotation.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Annotation(annotation),
        });
        if let Some(params) = &annotation.constructor_params {
            for param in params {
                self.parameter(param);
            }
        }
    }

    pub(super) fn macro_declaration(
        &mut self,
        macro_decl: &'a MacroDeclaration,
        node: Option<NodeId>,
        owner: &OwnerInfo,
    ) {
        self.record_type_parameter_scope(macro_decl.span, &macro_decl.type_params);
        self.decls.push(DeclEntry {
            name: macro_decl.name.name.clone(),
            name_span: macro_decl.name.span,
            full_span: macro_decl.span,
            node,
            owner: owner.clone(),
            kind: DeclKind::Macro(macro_decl),
        });
        let display = type_parameter_display(&macro_decl.name.name, &macro_decl.type_params);
        for param in &macro_decl.type_params {
            self.record_type_parameter(param, &display);
        }
        for param in &macro_decl.params {
            self.parameter(param);
        }
        if let Some(return_type) = &macro_decl.return_type {
            self.ty(return_type);
        }
        if let Some(body) = &macro_decl.body {
            self.macro_bodies.push(body.span);
            self.block(body);
        }
    }

    pub(super) fn parameter(&mut self, param: &'a Parameter) {
        for name in binding_idents(&param.pattern) {
            self.decls.push(DeclEntry {
                name: name.name.clone(),
                name_span: name.span,
                full_span: param.span,
                node: None,
                owner: OwnerInfo::none(),
                kind: DeclKind::Parameter { param },
            });
        }
        if let Some(ty) = &param.ty {
            self.ty(ty);
        }
        if let Some(default) = &param.default {
            self.expr(default);
        }
    }

    pub(super) fn record_type_parameter(&mut self, param: &'a TypeParameter, owner_display: &str) {
        self.decls.push(DeclEntry {
            name: param.name.name.clone(),
            name_span: param.name.span,
            full_span: param.span,
            node: None,
            owner: OwnerInfo::none(),
            kind: DeclKind::TypeParameter {
                param,
                owner_display: owner_display.to_string(),
            },
        });
        if let Some(constraint) = &param.constraint {
            self.ty(constraint);
        }
        if let Some(default) = &param.default {
            self.ty(default);
        }
    }
}
