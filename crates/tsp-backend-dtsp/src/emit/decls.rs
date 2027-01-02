//! Module item, export, function, class, namespace, macro, and variable emission.

use std::collections::BTreeSet;

use tsp_sema::ty::{CapabilityKey, Type};
use tsp_syntax::ast::{
    Annotation, ClassDeclaration, Declaration, ExportDeclaration, ExportKind, ExportModifier,
    FunctionDeclaration, InterfaceDeclaration, MacroDeclaration, ModuleItem, NamespaceDeclaration,
    NamespaceItem, Statement, StmtKind, VariableKind, VariableStmt,
};

use super::members::ClassMemberEmitContext;
use super::names::{
    binding_names, declaration_is_exported, declaration_name, has_inject_annotation,
    has_throws_annotation, is_inject_annotation, is_supporting_type_declaration,
};
use super::Emitter;
use crate::render::{child_indent, export_prefix, quote_string, render_import_specifier};

impl Emitter<'_> {
    pub(super) fn emit_module_item(
        &mut self,
        item: &ModuleItem,
        out: &mut String,
    ) -> Result<(), String> {
        match item {
            ModuleItem::Import(import) => self.emit_import(import, "", out),
            ModuleItem::Export(export) => self.emit_export_declaration(export, "", out),
            ModuleItem::ExportDefault(default) => self.emit_export_default(default, "", out),
            ModuleItem::Statement(statement) => self.emit_top_level_statement(statement, out),
        }
    }

    pub(super) fn emit_top_level_statement(
        &mut self,
        statement: &Statement,
        out: &mut String,
    ) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Decl(declaration) => {
                let exported = declaration_is_exported(declaration);
                let locally_exported = declaration_name(declaration)
                    .is_some_and(|name| self.local_exports.contains(name));
                if !exported && !locally_exported && !is_supporting_type_declaration(declaration) {
                    return Ok(());
                }
                self.emit_declaration(declaration, Some(statement.id), true, "", out)
            }
            StmtKind::Variable(variable) => {
                if variable.kind == VariableKind::Using {
                    return Ok(());
                }
                let locally_exported = binding_names(&variable.pattern)
                    .iter()
                    .any(|name| self.local_exports.contains(*name));
                if !variable.is_export && !locally_exported {
                    return Ok(());
                }
                self.emit_variable(variable, statement.annotations.as_slice(), true, "", out)
            }
            StmtKind::TypeAlias(alias) => {
                self.emit_type_alias(alias, statement.annotations.as_slice(), "", out);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn emit_declaration(
        &mut self,
        declaration: &Declaration,
        node_id: Option<tsp_syntax::ast::NodeId>,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        match declaration {
            Declaration::Class(class) => self.emit_class(class, top_level, indent, out),
            Declaration::Function(function) => {
                self.emit_function(function, node_id, top_level, indent, out);
                Ok(())
            }
            Declaration::Interface(interface) => {
                self.emit_interface(interface, indent, out);
                Ok(())
            }
            Declaration::Effect(effect) => {
                self.emit_effect(effect, indent, out);
                Ok(())
            }
            Declaration::Enum(enumeration) => {
                self.emit_enum(enumeration, top_level, indent, out);
                Ok(())
            }
            Declaration::TypeBlock(type_block) => {
                self.emit_type_block(type_block, indent, out);
                Ok(())
            }
            Declaration::Namespace(namespace) => {
                self.emit_namespace(namespace, top_level, indent, out)
            }
            Declaration::Annotation(annotation) => {
                self.emit_annotation(annotation, indent, out);
                Ok(())
            }
            Declaration::Macro(macro_declaration) => {
                self.emit_macro(macro_declaration, top_level, indent, out);
                Ok(())
            }
            Declaration::DeclareGlobal(_) => Ok(()),
        }
    }

    pub(super) fn emit_export_declaration(
        &mut self,
        export: &ExportDeclaration,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        self.emit_annotations(&export.annotations, indent, out);
        out.push_str(indent);
        out.push_str("export");
        if export.is_type_only {
            out.push_str(" type");
        }
        match &export.kind {
            ExportKind::Named(specifiers, source) => {
                out.push_str(" { ");
                out.push_str(
                    &specifiers
                        .iter()
                        .map(render_import_specifier)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                out.push_str(" }");
                if let Some(source) = source {
                    out.push_str(" from ");
                    let specifier = tsp_syntax::decode_string_literal(source);
                    out.push_str(&quote_string(&self.rebase_specifier(&specifier)));
                }
            }
            ExportKind::All(alias, source) => {
                out.push_str(" *");
                if let Some(alias) = alias {
                    out.push_str(" as ");
                    out.push_str(&alias.name);
                }
                out.push_str(" from ");
                let specifier = tsp_syntax::decode_string_literal(source);
                out.push_str(&quote_string(&self.rebase_specifier(&specifier)));
            }
        }
        out.push_str(";\n");
        Ok(())
    }

    pub(super) fn emit_export_default(
        &mut self,
        default: &tsp_syntax::ast::ExportDefaultDeclaration,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        let expression = match &default.expr.kind {
            tsp_syntax::ast::ExprKind::Paren(inner) => inner,
            _ => &default.expr,
        };
        let tsp_syntax::ast::ExprKind::Ident(ident) = &expression.kind else {
            return Err(
                "cannot emit `export default` for a non-identifier runtime expression".to_owned(),
            );
        };
        self.emit_doc_comment(default.span.start, indent, out);
        self.emit_annotations(&default.annotations, indent, out);
        // A local default alias reuses the implementation link emitted on its
        // declaration. Imported aliases already point at their source module;
        // adding a second link on the alias would duplicate the target.
        out.push_str(indent);
        out.push_str("export default ");
        out.push_str(&ident.name);
        out.push_str(";\n");
        Ok(())
    }

    pub(super) fn emit_function(
        &mut self,
        function: &FunctionDeclaration,
        node_id: Option<tsp_syntax::ast::NodeId>,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(function.span.start, indent, out);
        self.emit_annotations(&function.annotations, indent, out);
        let mut forward = Vec::new();
        let mut row_suffix = String::new();
        if let Some(symbol) = function
            .name
            .as_ref()
            .and_then(|name| self.model.analysis().span_refs.get(&name.span).copied())
        {
            let overload = node_id.and_then(|node_id| {
                self.model
                    .analysis()
                    .symbols
                    .symbol(symbol)
                    .overloads
                    .iter()
                    .position(|candidate| *candidate == node_id)
            });
            let indices = self
                .model
                .type_of_symbol(symbol)
                .map(|ty| self.model.callable_forward_param_indices(ty, overload))
                .unwrap_or_default();
            forward = self.needed_forward_indices(&function.params, &indices);
            row_suffix = self.row_var_suffix_for_symbol(symbol, overload);
            if !has_inject_annotation(self.model, &function.annotations) {
                let keys = self.model.effects().requirements_of(symbol).to_vec();
                self.emit_synthesized_injects(&keys, indent, out);
            }
        }
        if !has_throws_annotation(self.model, &function.annotations) {
            self.emit_synthesized_throws(function.span, indent, out);
        }
        if top_level {
            let symbol_override =
                if function.export == ExportModifier::ExportDefault && function.name.is_none() {
                    Some("default")
                } else {
                    None
                };
            self.emit_implementation_annotation(symbol_override, indent, out);
        }
        out.push_str(indent);
        out.push_str(export_prefix(function.export));
        if function.is_async {
            out.push_str("async ");
        }
        out.push_str("function");
        if function.is_generator {
            out.push('*');
        }
        if let Some(name) = &function.name {
            out.push(' ');
            out.push_str(&name.name);
        }
        out.push_str(&self.render_type_params(&function.type_params));
        out.push_str(&self.render_params_with_forward(&function.params, &forward));
        let inferred = self.inferred_return_type(function.return_type.as_ref(), function.span);
        out.push_str(&self.render_return_type(
            function.return_type.as_ref(),
            inferred.as_deref(),
            true,
        ));
        out.push_str(&row_suffix);
        out.push_str(";\n");
    }

    pub(super) fn emit_class(
        &mut self,
        class: &ClassDeclaration,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        self.emit_doc_comment(class.span.start, indent, out);
        let class_annotations: Vec<_> = class
            .annotations
            .iter()
            .filter(|annotation| !is_inject_annotation(self.model, annotation))
            .cloned()
            .collect();
        self.emit_annotations(&class_annotations, indent, out);
        let class_symbol = class
            .name
            .as_ref()
            .and_then(|name| self.model.analysis().span_refs.get(&name.span).copied());
        if top_level {
            let symbol_override =
                if class.export == ExportModifier::ExportDefault && class.name.is_none() {
                    Some("default")
                } else {
                    None
                };
            self.emit_implementation_annotation(symbol_override, indent, out);
        }
        out.push_str(indent);
        out.push_str(export_prefix(class.export));
        if class.is_abstract {
            out.push_str("abstract ");
        }
        out.push_str("class");
        if let Some(name) = &class.name {
            out.push(' ');
            out.push_str(&name.name);
        }
        out.push_str(&self.render_type_params(&class.type_params));
        if let Some(extends) = &class.extends {
            out.push_str(" extends ");
            out.push_str(&self.slice(extends.span));
        }
        if !class.implements.is_empty() {
            out.push_str(" implements ");
            out.push_str(
                &class
                    .implements
                    .iter()
                    .map(|ty| self.slice(ty.span))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        out.push_str(" {\n");
        let member_indent = child_indent(indent);
        let constructor_injects = self.class_constructor_injects(class_symbol);
        let mut constructor_index = 0usize;
        let mut method_overloads = std::collections::HashMap::<String, usize>::new();
        let mut has_explicit_constructor = false;
        for member in &class.members {
            if matches!(member, tsp_syntax::ast::ClassMember::Constructor { .. }) {
                has_explicit_constructor = true;
            }
            let method_overload = match member {
                tsp_syntax::ast::ClassMember::Method { name, .. } => {
                    let next = method_overloads.entry(name.name.clone()).or_default();
                    let index = *next;
                    *next += 1;
                    Some(index)
                }
                _ => None,
            };
            self.emit_class_member(
                member,
                ClassMemberEmitContext {
                    owner: class_symbol,
                    constructor_injects: &constructor_injects,
                    method_overload,
                    constructor_index: &mut constructor_index,
                    indent: &member_indent,
                    out,
                },
            )?;
        }
        if !has_explicit_constructor {
            let implicit_throws = self.model.inferred_throws_type(class.span).is_some();
            if !constructor_injects.is_empty() || implicit_throws {
                self.emit_synthesized_injects(&constructor_injects, &member_indent, out);
                self.emit_synthesized_throws(class.span, &member_indent, out);
                out.push_str(&member_indent);
                out.push_str("constructor();\n");
            }
        }
        out.push_str(indent);
        out.push_str("}\n\n");
        Ok(())
    }

    /// Capabilities that construction must declare in addition to emitted
    /// `@Inject` fields and inherited construction requirements.
    pub(super) fn class_constructor_injects(
        &self,
        symbol: Option<tsp_sema::SymbolId>,
    ) -> Vec<CapabilityKey> {
        let Some(symbol) = symbol else {
            return Vec::new();
        };
        let mut already_declared = BTreeSet::new();
        if let Some(info) = self.model.registry().class(symbol) {
            already_declared.extend(info.field_injects.iter().cloned());
            if let Some(base) = info.base_class {
                if let Type::Nominal { symbol: base, .. } = self.model.types().get(base) {
                    already_declared.extend(
                        self.model
                            .effects()
                            .class_requirements_of(*base)
                            .iter()
                            .cloned(),
                    );
                }
            }
        }
        self.model
            .effects()
            .class_requirements_of(symbol)
            .iter()
            .filter(|key| !already_declared.contains(*key))
            .cloned()
            .collect()
    }

    pub(super) fn emit_interface(
        &mut self,
        interface: &InterfaceDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(interface.span.start, indent, out);
        self.emit_annotations(&interface.annotations, indent, out);
        let interface_symbol = self
            .model
            .analysis()
            .span_refs
            .get(&interface.name.span)
            .copied();
        out.push_str(indent);
        if interface.is_export {
            out.push_str("export ");
        }
        out.push_str("interface ");
        out.push_str(&interface.name.name);
        out.push_str(&self.render_type_params(&interface.type_params));
        if !interface.extends.is_empty() {
            out.push_str(" extends ");
            out.push_str(
                &interface
                    .extends
                    .iter()
                    .map(|ty| self.slice(ty.span))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        out.push_str(" {\n");
        let member_indent = child_indent(indent);
        let mut method_overloads = std::collections::HashMap::<String, usize>::new();
        let mut call_signature_index = 0usize;
        for member in &interface.members {
            let method_overload = match member {
                tsp_syntax::ast::InterfaceMember::Method { name, .. } => {
                    let next = method_overloads.entry(name.name.clone()).or_default();
                    let index = *next;
                    *next += 1;
                    Some(index)
                }
                _ => None,
            };
            let call_signature = match member {
                tsp_syntax::ast::InterfaceMember::CallSignature { .. } => {
                    let index = call_signature_index;
                    call_signature_index += 1;
                    Some(index)
                }
                _ => None,
            };
            self.emit_interface_member(
                member,
                interface_symbol,
                method_overload,
                call_signature,
                &member_indent,
                out,
            );
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    /// Emits an `effect` declaration: annotations, docs, export modifier,
    /// generics, `extends`, and its abstract operation signatures.
    pub(super) fn emit_effect(
        &mut self,
        effect: &tsp_syntax::ast::EffectDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(effect.span.start, indent, out);
        self.emit_annotations(&effect.annotations, indent, out);
        out.push_str(indent);
        if effect.is_export {
            out.push_str("export ");
        }
        out.push_str("effect ");
        out.push_str(&effect.name.name);
        out.push_str(&self.render_type_params(&effect.type_params));
        if !effect.extends.is_empty() {
            out.push_str(" extends ");
            out.push_str(
                &effect
                    .extends
                    .iter()
                    .map(|ty| self.slice(ty.span))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        out.push_str(" {\n");
        let member_indent = child_indent(indent);
        for operation in &effect.operations {
            self.emit_doc_comment(operation.span.start, &member_indent, out);
            self.emit_annotations(&operation.annotations, &member_indent, out);
            out.push_str(&member_indent);
            out.push_str(&operation.name.name);
            out.push_str(&self.render_type_params(&operation.type_params));
            out.push_str(&self.render_params(&operation.params));
            out.push_str(&self.render_return_type(Some(&operation.return_type), None, false));
            out.push_str(";\n");
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_namespace(
        &mut self,
        namespace: &NamespaceDeclaration,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        self.emit_doc_comment(namespace.span.start, indent, out);
        self.emit_annotations(&namespace.annotations, indent, out);
        if top_level {
            self.emit_implementation_annotation(None, indent, out);
        }
        out.push_str(indent);
        if namespace.is_export {
            out.push_str("export ");
        }
        out.push_str("namespace ");
        out.push_str(
            &namespace
                .name
                .parts
                .iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        );
        out.push_str(" {\n");
        let item_indent = child_indent(indent);
        for item in &namespace.items {
            match item {
                NamespaceItem::Import(import) => self.emit_import(import, &item_indent, out)?,
                NamespaceItem::Export(export) => {
                    self.emit_export_declaration(export, &item_indent, out)?
                }
                NamespaceItem::Statement(statement) => {
                    self.emit_namespace_statement(statement, &item_indent, out)?
                }
            }
        }
        out.push_str(indent);
        out.push_str("}\n\n");
        Ok(())
    }

    pub(super) fn emit_namespace_statement(
        &mut self,
        statement: &Statement,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Decl(declaration) if declaration_is_exported(declaration) => {
                self.emit_declaration(declaration, Some(statement.id), false, indent, out)
            }
            StmtKind::Variable(variable)
                if variable.is_export && variable.kind != VariableKind::Using =>
            {
                self.emit_variable(variable, &statement.annotations, false, indent, out)
            }
            StmtKind::TypeAlias(alias) if alias.is_export => {
                self.emit_type_alias(alias, &statement.annotations, indent, out);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn emit_macro(
        &mut self,
        macro_declaration: &MacroDeclaration,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(macro_declaration.span.start, indent, out);
        self.emit_annotations(&macro_declaration.annotations, indent, out);
        if top_level {
            self.emit_implementation_annotation(None, indent, out);
        }
        out.push_str(indent);
        if macro_declaration.is_export {
            out.push_str("export ");
        }
        if macro_declaration.is_async {
            out.push_str("async ");
        }
        out.push_str("macro ");
        out.push_str(&macro_declaration.name.name);
        out.push_str(&self.render_type_params(&macro_declaration.type_params));
        out.push_str(&self.render_params(&macro_declaration.params));
        let inferred = self.inferred_return_type(
            macro_declaration.return_type.as_ref(),
            macro_declaration.span,
        );
        out.push_str(&self.render_return_type(
            macro_declaration.return_type.as_ref(),
            inferred.as_deref(),
            true,
        ));
        out.push_str(";\n");
    }

    pub(super) fn emit_variable(
        &mut self,
        variable: &VariableStmt,
        annotations: &[Annotation],
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        self.emit_doc_comment(variable.span.start, indent, out);
        self.emit_annotations(annotations, indent, out);
        if top_level {
            self.emit_implementation_annotation(None, indent, out);
        }
        out.push_str(indent);
        if variable.is_export {
            out.push_str("export ");
        }
        out.push_str(match variable.kind {
            VariableKind::Const => "const ",
            VariableKind::Let => "let ",
            VariableKind::Using => {
                return Err("`using` declarations are not valid in declaration files".to_owned())
            }
        });
        out.push_str(&self.render_binding_pattern(&variable.pattern));
        let ty = match &variable.ty {
            Some(ty) => self.slice(ty.span),
            None => self
                .inferred_binding_type(&variable.pattern)
                .unwrap_or_else(|| "unknown".to_owned()),
        };
        out.push_str(": ");
        out.push_str(&ty);
        out.push_str(";\n");
        Ok(())
    }
}
