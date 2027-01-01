//! Declaration AST traversal and `.d.tsp` emission.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use tsp_diagnostics::Span;
use tsp_sema::{ModuleId, SemanticModel};
use tsp_syntax::ast::{
    Annotation, AnnotationDeclaration, BindingPattern, ClassDeclaration, ClassMember, Declaration,
    EnumBody, EnumDeclaration, ExportDeclaration, ExportKind, ExportModifier, FunctionDeclaration,
    ImportClause, ImportDeclaration, InterfaceDeclaration, InterfaceMember, MacroDeclaration,
    ModuleItem, NamespaceDeclaration, NamespaceItem, SourceFile, Statement, StmtKind,
    TypeAliasStmt, TypeDeclaration, VariableKind, VariableStmt,
};
use tsp_syntax::doc_comment::{normalize_block_indent, DocCommentIndex};

use crate::paths::{join_posix, path_to_posix, relative_posix_path};
use crate::render::{
    access_prefix, annotation_constructor_start, child_indent, emit_member_prefix, export_prefix,
    quote_string, render_constant_enum_member, render_import_specifier, render_tagged_enum_member,
    type_block_item_span,
};

pub(super) struct Emitter<'a> {
    pub(super) model: &'a SemanticModel,
    pub(super) module_id: ModuleId,
    pub(super) source: &'a str,
    pub(super) output_dir: PathBuf,
    pub(super) mirror_outputs: Option<HashMap<ModuleId, PathBuf>>,
    pub(super) implementation_path: String,
    pub(super) local_exports: HashSet<String>,
    pub(super) used_implementation: bool,
    pub(super) used_inject: bool,
    pub(super) docs: DocCommentIndex,
    pub(super) module_doc_start: Option<usize>,
}

/// Validates one implementation module and emits its declaration text.
pub(super) fn emit_module_declaration(
    model: &SemanticModel,
    module_id: ModuleId,
    output_dtsp_path: &Path,
    mirror_outputs: Option<&HashMap<ModuleId, PathBuf>>,
) -> Result<String, String> {
    let module = model.modules().module(module_id);
    if module.is_declaration_file {
        return Err(format!(
            "cannot generate a declaration file from declaration module `{}`",
            module.path
        ));
    }
    if module.is_stdlib {
        return Err("cannot generate a declaration file from a standard-library module".to_owned());
    }

    let source = model.sources().get(module.source_id).text().to_owned();
    let output_path = output_dtsp_path.to_path_buf();
    let output_dir = output_path
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .to_path_buf();
    let implementation_path = relative_posix_path(
        &path_to_posix(&output_dir),
        &path_to_posix(Path::new(&module.path)),
    )?;
    let local_exports = collect_local_export_names(&module.ast);
    let docs = DocCommentIndex::new(&source);
    let emitter = Emitter {
        model,
        module_id,
        source: &source,
        output_dir,
        mirror_outputs: mirror_outputs.cloned(),
        implementation_path,
        local_exports,
        used_implementation: false,
        used_inject: false,
        docs,
        module_doc_start: None,
    };
    emitter.emit()
}

/// Returns every module specifier used by a static import or re-export.
pub(super) fn relative_module_specifiers(ast: &SourceFile) -> Vec<String> {
    let mut specifiers = Vec::new();
    for item in &ast.items {
        match item {
            ModuleItem::Import(import) => {
                specifiers.push(tsp_syntax::decode_string_literal(&import.source));
            }
            ModuleItem::Export(export) => match &export.kind {
                ExportKind::Named(_, Some(source)) | ExportKind::All(_, source) => {
                    specifiers.push(tsp_syntax::decode_string_literal(source));
                }
                ExportKind::Named(_, None) => {}
            },
            ModuleItem::ExportDefault(_) | ModuleItem::Statement(_) => {}
        }
    }
    specifiers
}

fn module_item_start(item: &ModuleItem) -> Option<u32> {
    Some(match item {
        ModuleItem::Import(import) => import.span.start,
        ModuleItem::Export(export) => export.span.start,
        ModuleItem::ExportDefault(default) => default.span.start,
        ModuleItem::Statement(statement) => statement.span.start,
    })
}

/// Whether the source module already imports the unaliased `Inject` macro from
/// the standard library. A file that aliases it would need a second import to
/// bind the synthesized annotation name.
fn imports_inject(ast: &SourceFile) -> bool {
    ast.items.iter().any(|item| match item {
        ModuleItem::Import(import) => {
            tsp_syntax::decode_string_literal(&import.source) == "std"
                && import.clause.as_ref().is_some_and(|clause| {
                    clause.named.as_ref().is_some_and(|named| {
                        named.iter().any(|specifier| {
                            specifier.alias.is_none() && specifier.name.name == "Inject"
                        })
                    })
                })
        }
        _ => false,
    })
}

/// Whether a declaration head spells out an explicit `@Inject(...)` contract.
fn has_inject_annotation(annotations: &[Annotation]) -> bool {
    annotations.iter().any(|annotation| {
        annotation
            .name
            .parts
            .last()
            .is_some_and(|part| part.name == "Inject")
    })
}

impl Emitter<'_> {
    pub(super) fn emit(mut self) -> Result<String, String> {
        let ast = self.model.modules().module(self.module_id).ast.clone();
        let first_item_start = ast.items.first().and_then(module_item_start);
        let module_doc = self.docs.module_doc(first_item_start).cloned();
        self.module_doc_start = module_doc.as_ref().map(|block| block.start());
        let mut body = String::new();
        for item in &ast.items {
            self.emit_module_item(item, &mut body)?;
        }

        let mut output = String::new();
        if let Some(block) = module_doc {
            output.push_str(&normalize_block_indent(block.raw(), ""));
            output.push('\n');
            if self.used_implementation || !body.is_empty() {
                output.push('\n');
            }
        }
        if self.used_inject && !imports_inject(&ast) {
            output.push_str("import { Inject } from \"std\";\n");
        }
        if self.used_implementation {
            output.push_str("import { Implementation } from \"std\";\n");
        }
        if self.used_inject || self.used_implementation {
            output.push('\n');
        }
        output.push_str(&body);
        Ok(output)
    }

    /// Emits synthesized `@Inject(...)` annotation lines for an exported
    /// declaration whose source head omitted them. Only called with keys that
    /// are not already declared in the emitted declaration body.
    pub(super) fn emit_synthesized_injects(
        &mut self,
        keys: &[tsp_sema::ty::CapabilityKey],
        indent: &str,
        out: &mut String,
    ) {
        let lines = self.model.inject_annotation_lines(keys);
        if lines.is_empty() {
            return;
        }
        self.used_inject = true;
        for line in lines {
            out.push_str(indent);
            out.push_str(&line);
            out.push('\n');
        }
    }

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
                self.emit_declaration(declaration, true, "", out)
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
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        match declaration {
            Declaration::Class(class) => self.emit_class(class, top_level, indent, out),
            Declaration::Function(function) => {
                self.emit_function(function, top_level, indent, out);
                Ok(())
            }
            Declaration::Interface(interface) => {
                self.emit_interface(interface, indent, out);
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

    pub(super) fn emit_import(
        &mut self,
        import: &ImportDeclaration,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        // Side-effect-only imports describe runtime initialization, which is
        // not part of a declaration contract.
        let Some(clause) = &import.clause else {
            return Ok(());
        };
        self.emit_annotations(&import.annotations, indent, out);
        out.push_str(indent);
        out.push_str("import");
        if import.is_type_only {
            out.push_str(" type");
        }
        out.push(' ');
        out.push_str(&self.render_import_clause(clause));
        out.push_str(" from ");
        let specifier = tsp_syntax::decode_string_literal(&import.source);
        out.push_str(&quote_string(&self.rebase_specifier(&specifier)));
        out.push_str(";\n");
        Ok(())
    }

    pub(super) fn render_import_clause(&self, clause: &ImportClause) -> String {
        let mut parts = Vec::new();
        if let Some(default) = &clause.default {
            parts.push(default.name.clone());
        }
        if let Some(namespace) = &clause.namespace {
            parts.push(format!("* as {}", namespace.name));
        }
        if let Some(named) = &clause.named {
            parts.push(format!(
                "{{ {} }}",
                named
                    .iter()
                    .map(render_import_specifier)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        parts.join(", ")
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
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(function.span.start, indent, out);
        self.emit_annotations(&function.annotations, indent, out);
        if !has_inject_annotation(&function.annotations) {
            if let Some(symbol) = function
                .name
                .as_ref()
                .and_then(|name| self.model.analysis().span_refs.get(&name.span).copied())
            {
                let keys = self.model.effects().requirements_of(symbol).to_vec();
                self.emit_synthesized_injects(&keys, indent, out);
            }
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
        out.push_str(&self.render_params(&function.params));
        let inferred = self
            .model
            .body_return_type(function.span)
            .map(|ty| self.model.display_type(ty));
        out.push_str(&self.render_return_type(
            function.return_type.as_ref(),
            inferred.as_deref(),
            true,
        ));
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
        self.emit_annotations(&class.annotations, indent, out);
        if !has_inject_annotation(&class.annotations) {
            if let Some(symbol) = class
                .name
                .as_ref()
                .and_then(|name| self.model.analysis().span_refs.get(&name.span).copied())
            {
                // `@Inject readonly` fields and constructor annotations are
                // copied into the declaration body below, so only the extra
                // aggregated capabilities belong on the class head.
                let body_declared: Vec<tsp_sema::ty::CapabilityKey> = self
                    .model
                    .registry()
                    .class(symbol)
                    .map(|info| {
                        info.constructors
                            .iter()
                            .flat_map(|ctor| ctor.injects.iter().cloned())
                            .collect()
                    })
                    .unwrap_or_default();
                let keys: Vec<tsp_sema::ty::CapabilityKey> = self
                    .model
                    .effects()
                    .class_requirements_of(symbol)
                    .iter()
                    .filter(|key| !body_declared.contains(key))
                    .cloned()
                    .collect();
                self.emit_synthesized_injects(&keys, indent, out);
            }
        }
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
        for member in &class.members {
            self.emit_class_member(member, &member_indent, out)?;
        }
        out.push_str(indent);
        out.push_str("}\n\n");
        Ok(())
    }

    pub(super) fn emit_class_member(
        &mut self,
        member: &ClassMember,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        match member {
            ClassMember::StaticBlock { .. } => {}
            ClassMember::Field {
                annotations,
                access,
                is_static,
                is_abstract,
                is_readonly,
                name,
                is_optional,
                ty,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, *is_readonly);
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(": ");
                out.push_str(&self.field_type(name.span, ty.as_ref(), *span));
                out.push_str(";\n");
            }
            ClassMember::Method {
                annotations,
                access,
                is_static,
                is_abstract,
                is_async,
                is_generator,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                if !has_inject_annotation(annotations) {
                    if let Some(symbol) = self.model.analysis().span_refs.get(&name.span).copied() {
                        let keys = self.model.effects().requirements_of(symbol).to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                if *is_async {
                    out.push_str("async ");
                }
                if *is_generator {
                    out.push('*');
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                let inferred = self
                    .model
                    .body_return_type(*span)
                    .map(|ty| self.model.display_type(ty));
                out.push_str(&self.render_return_type(
                    return_type.as_ref(),
                    inferred.as_deref(),
                    true,
                ));
                out.push_str(";\n");
            }
            ClassMember::Getter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                out.push_str("get ");
                out.push_str(&name.name);
                out.push_str("()");
                let inferred = self
                    .model
                    .body_return_type(*span)
                    .map(|ty| self.model.display_type(ty));
                out.push_str(&self.render_return_type(
                    return_type.as_ref(),
                    inferred.as_deref(),
                    false,
                ));
                out.push_str(";\n");
            }
            ClassMember::Setter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                param,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                out.push_str("set ");
                out.push_str(&name.name);
                out.push('(');
                out.push_str(&self.render_parameter(param));
                out.push_str(");\n");
            }
            ClassMember::Constructor {
                annotations,
                access,
                type_params,
                params,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if let Some(access) = access {
                    out.push_str(access_prefix(*access));
                }
                out.push_str("constructor");
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(";\n");
            }
        }
        Ok(())
    }

    pub(super) fn emit_interface(
        &self,
        interface: &InterfaceDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(interface.span.start, indent, out);
        self.emit_annotations(&interface.annotations, indent, out);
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
        for member in &interface.members {
            self.emit_interface_member(member, &member_indent, out);
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_interface_member(
        &self,
        member: &InterfaceMember,
        indent: &str,
        out: &mut String,
    ) {
        match member {
            InterfaceMember::Field {
                annotations,
                is_readonly,
                name,
                is_optional,
                ty,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if *is_readonly {
                    out.push_str("readonly ");
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(": ");
                out.push_str(&self.slice(ty.span));
                out.push_str(";\n");
            }
            InterfaceMember::Method {
                annotations,
                is_default,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
            InterfaceMember::Getter {
                annotations,
                is_default,
                name,
                return_type,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str("get ");
                out.push_str(&name.name);
                out.push_str("()");
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
            InterfaceMember::Setter {
                annotations,
                is_default,
                name,
                param,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str("set ");
                out.push_str(&name.name);
                out.push('(');
                out.push_str(&self.render_parameter(param));
                out.push_str(");\n");
            }
            InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
            InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                out.push_str("new");
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
        }
    }

    pub(super) fn emit_enum(
        &mut self,
        enumeration: &EnumDeclaration,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(enumeration.span.start, indent, out);
        self.emit_annotations(&enumeration.annotations, indent, out);
        if top_level {
            self.emit_implementation_annotation(None, indent, out);
        }
        out.push_str(indent);
        if enumeration.is_export {
            out.push_str("export ");
        }
        out.push_str("enum ");
        out.push_str(&enumeration.name.name);
        out.push_str(&self.render_type_params(&enumeration.type_params));
        out.push_str(" {\n");
        let member_indent = child_indent(indent);
        match &enumeration.body {
            EnumBody::Constant(members) => {
                for (index, member) in members.iter().enumerate() {
                    self.emit_doc_comment(member.span.start, &member_indent, out);
                    out.push_str(&member_indent);
                    out.push_str(&render_constant_enum_member(member));
                    if index + 1 < members.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
            }
            EnumBody::Tagged(members) => {
                for (index, member) in members.iter().enumerate() {
                    self.emit_doc_comment(member.span.start, &member_indent, out);
                    out.push_str(&member_indent);
                    out.push_str(&render_tagged_enum_member(member, self));
                    if index + 1 < members.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
            }
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_type_block(
        &self,
        declaration: &TypeDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(declaration.span.start, indent, out);
        self.emit_annotations(&declaration.annotations, indent, out);
        out.push_str(indent);
        if declaration.is_export {
            out.push_str("export ");
        }
        out.push_str("type ");
        out.push_str(&declaration.name.name);
        out.push_str(&self.render_type_params(&declaration.type_params));
        if let Some(ty) = &declaration.ty {
            out.push_str(": ");
            out.push_str(&self.slice(ty.span));
        }
        out.push_str(" {\n");
        let item_indent = child_indent(indent);
        for item in &declaration.block.items {
            let span = type_block_item_span(item);
            self.emit_doc_comment(span.start, &item_indent, out);
            out.push_str(&item_indent);
            out.push_str(&self.slice(span));
            out.push_str(";\n");
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_type_alias(
        &self,
        alias: &TypeAliasStmt,
        annotations: &[Annotation],
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(alias.span.start, indent, out);
        self.emit_annotations(annotations, indent, out);
        out.push_str(indent);
        if alias.is_export {
            out.push_str("export ");
        }
        out.push_str("type ");
        out.push_str(&alias.name.name);
        out.push_str(&self.render_type_params(&alias.type_params));
        out.push_str(" = ");
        out.push_str(&self.slice(alias.ty.span));
        out.push_str(";\n\n");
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
                self.emit_declaration(declaration, false, indent, out)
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

    pub(super) fn emit_annotation(
        &self,
        annotation: &AnnotationDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(annotation.span.start, indent, out);
        self.emit_annotations(&annotation.annotations, indent, out);
        out.push_str(indent);
        if annotation.is_export {
            out.push_str("export ");
        }
        out.push_str("annotation ");
        out.push_str(&annotation.name.name);
        out.push_str(" {");
        if let Some(params) = &annotation.constructor_params {
            let member_indent = child_indent(indent);
            out.push('\n');
            if let Some(start) = annotation_constructor_start(self.source, annotation) {
                self.emit_doc_comment(start, &member_indent, out);
            }
            out.push_str(&member_indent);
            out.push_str("constructor");
            out.push_str(&self.render_params(params));
            out.push_str(";\n");
            out.push_str(indent);
        }
        out.push_str("}\n\n");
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
        let inferred = self
            .model
            .body_return_type(macro_declaration.span)
            .map(|ty| self.model.display_type(ty));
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
        let ty = variable
            .ty
            .as_ref()
            .map(|ty| self.slice(ty.span))
            .or_else(|| self.inferred_binding_type(&variable.pattern))
            .unwrap_or_else(|| "unknown".to_owned());
        out.push_str(": ");
        out.push_str(&ty);
        out.push_str(";\n");
        Ok(())
    }

    pub(super) fn inferred_binding_type(&self, pattern: &BindingPattern) -> Option<String> {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let symbol = self.model.analysis().span_refs.get(&name.span).copied()?;
                let ty = self.model.type_of_symbol(symbol)?;
                Some(self.model.display_type(ty))
            }
            BindingPattern::Array { .. } => None,
        }
    }

    pub(super) fn slice(&self, span: Span) -> String {
        let start = (span.start as usize).min(self.source.len());
        let end = (span.end as usize).min(self.source.len());
        if start >= end {
            String::new()
        } else {
            self.source[start..end].trim().to_owned()
        }
    }

    pub(super) fn rebase_specifier(&self, specifier: &str) -> String {
        if let Some(outputs) = &self.mirror_outputs {
            if let Some(target_id) = self
                .model
                .modules()
                .resolve_specifier(self.module_id, specifier)
            {
                if let Some(target_output) = outputs.get(&target_id) {
                    return relative_posix_path(
                        &path_to_posix(&self.output_dir),
                        &path_to_posix(target_output),
                    )
                    .unwrap_or_else(|_| specifier.to_owned());
                }
            }
        }
        if !(specifier.starts_with("./") || specifier.starts_with("../")) {
            return specifier.to_owned();
        }
        let module_path = self.model.modules().module(self.module_id).path.clone();
        let source_dir = Path::new(&module_path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let joined = join_posix(&path_to_posix(source_dir), specifier);
        relative_posix_path(&path_to_posix(&self.output_dir), &joined).unwrap_or_else(|_| {
            // A lexical fallback is still better than emitting a path relative
            // to the old declaration location. This branch is only reachable
            // when the caller mixes absolute and relative output paths.
            specifier.to_owned()
        })
    }
}

fn declaration_is_exported(declaration: &Declaration) -> bool {
    match declaration {
        Declaration::Class(class) => class.export != ExportModifier::None,
        Declaration::Function(function) => function.export != ExportModifier::None,
        Declaration::Interface(interface) => interface.is_export,
        Declaration::Enum(enumeration) => enumeration.is_export,
        Declaration::TypeBlock(type_block) => type_block.is_export,
        Declaration::Namespace(namespace) => namespace.is_export,
        Declaration::Annotation(annotation) => annotation.is_export,
        Declaration::Macro(macro_declaration) => macro_declaration.is_export,
        Declaration::DeclareGlobal(_) => false,
    }
}

/// Supporting type declarations may be reachable from an exported signature
/// even when they are not exported themselves. They contain no runtime code,
/// so keeping them in the declaration file preserves a self-contained contract.
fn is_supporting_type_declaration(declaration: &Declaration) -> bool {
    matches!(
        declaration,
        Declaration::Class(_)
            | Declaration::Interface(_)
            | Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_)
    )
}

fn declaration_name(declaration: &Declaration) -> Option<&str> {
    match declaration {
        Declaration::Class(class) => class.name.as_ref().map(|name| name.name.as_str()),
        Declaration::Function(function) => function.name.as_ref().map(|name| name.name.as_str()),
        Declaration::Interface(interface) => Some(interface.name.name.as_str()),
        Declaration::Enum(enumeration) => Some(enumeration.name.name.as_str()),
        Declaration::TypeBlock(type_block) => Some(type_block.name.name.as_str()),
        Declaration::Namespace(namespace) => {
            namespace.name.parts.first().map(|part| part.name.as_str())
        }
        Declaration::Annotation(annotation) => Some(annotation.name.name.as_str()),
        Declaration::Macro(macro_declaration) => Some(macro_declaration.name.name.as_str()),
        Declaration::DeclareGlobal(_) => None,
    }
}

fn collect_local_export_names(ast: &SourceFile) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &ast.items {
        match item {
            ModuleItem::Export(ExportDeclaration {
                kind: ExportKind::Named(specifiers, None),
                ..
            }) => {
                names.extend(
                    specifiers
                        .iter()
                        .map(|specifier| specifier.name.name.clone()),
                );
            }
            ModuleItem::ExportDefault(default) => {
                let expression = match &default.expr.kind {
                    tsp_syntax::ast::ExprKind::Paren(inner) => inner,
                    _ => &default.expr,
                };
                if let tsp_syntax::ast::ExprKind::Ident(ident) = &expression.kind {
                    names.insert(ident.name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

fn binding_names(pattern: &BindingPattern) -> Vec<&str> {
    match pattern {
        BindingPattern::Ident { name, .. } => vec![name.name.as_str()],
        BindingPattern::Array { elements, rest, .. } => {
            let mut names = Vec::new();
            for element in elements.iter().flatten() {
                names.extend(binding_names(element));
            }
            if let Some(rest) = rest {
                names.extend(binding_names(rest));
            }
            names
        }
    }
}
