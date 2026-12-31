//! Macro call discovery, annotation argument evaluation, and source rewrites.
//!
//! Input: a checked [`SemanticModel`] containing user macro declarations and
//! annotated declarations, class members, or statements.
//! Output: non-overlapping byte-range edits per module plus diagnostics from
//! macro evaluation.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{
    Annotation, Argument, BlockStmt, ClassMember, Declaration, ExportDeclaration,
    ExportDefaultDeclaration, ImportDeclaration, InterfaceMember, ModuleItem, NamespaceItem,
    Statement, StmtKind,
};

use super::ast_bridge::{
    build_target_value, class_member_target, export_default_target, export_target, import_target,
    interface_member_target, render_macro_result_info, statement_target, TargetNode,
};
use crate::eval::exec::Evaluator;
use crate::eval::host::{MacroHost, SourceFileSnapshot, TypeCheckerSnapshot};
use crate::macro_ast::{AstFactoryContext, AstNodeKind as Kind, RenderedText};
use crate::RuntimeValue;

/// One pending user-macro invocation attached to an AST target.
pub(crate) struct MacroInvocation {
    pub module: ModuleId,
    pub module_level: bool,
    pub member_container: Option<&'static str>,
    pub annotation_span: Span,
    pub rewrite_start: u32,
    pub rewrite_end: u32,
    pub remaining_prefix: String,
    /// Whether another non-stdlib user macro remains on this same target.
    pub has_pending_user_macro: bool,
    pub macro_symbol: SymbolId,
    pub target_value: RuntimeValue,
    pub args: Vec<Argument>,
}

/// One byte-range replacement in a module's source text.
#[derive(Debug)]
pub(crate) struct SourceEdit {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub replacement: RenderedText,
}

/// Finds the first user macro annotation for every annotated target.
///
/// Traversal is top-down: once a target carries a user macro, nested members
/// and statements stay inside its rewritten text and are revisited by the
/// next fixed-point iteration.
pub(crate) fn collect_invocations(model: &SemanticModel) -> Vec<MacroInvocation> {
    let mut collector = Collector {
        model,
        invocations: Vec::new(),
    };
    for module in model.modules().iter() {
        if module.is_stdlib {
            continue;
        }
        let source_text = model.sources().get(module.source_id).text();
        collector.collect_module(module.id, source_text, &module.ast.items);
    }
    collector.invocations
}

struct Collector<'a> {
    model: &'a SemanticModel,
    invocations: Vec<MacroInvocation>,
}

impl Collector<'_> {
    fn collect_module(&mut self, module: ModuleId, text: &str, items: &[ModuleItem]) {
        for item in items {
            match item {
                ModuleItem::Statement(statement) => {
                    self.visit_statement(module, text, statement);
                }
                ModuleItem::Import(import) => self.visit_import(module, text, import),
                ModuleItem::Export(export) => self.visit_export(module, text, export),
                ModuleItem::ExportDefault(default) => {
                    self.visit_export_default(module, text, default);
                }
            }
        }
    }

    fn visit_import(&mut self, module: ModuleId, text: &str, import: &ImportDeclaration) {
        let target = import_target(import);
        self.visit_annotated_target(module, text, &target);
    }

    fn visit_export(&mut self, module: ModuleId, text: &str, export: &ExportDeclaration) {
        let target = export_target(export);
        self.visit_annotated_target(module, text, &target);
    }

    fn visit_export_default(
        &mut self,
        module: ModuleId,
        text: &str,
        default: &ExportDefaultDeclaration,
    ) {
        let target = export_default_target(default);
        self.visit_annotated_target(module, text, &target);
    }

    /// Returns `true` when the target was fully handled by a macro invocation.
    fn visit_annotated_target(
        &mut self,
        module: ModuleId,
        text: &str,
        target: &TargetNode<'_>,
    ) -> bool {
        if let Some((annotation, macro_symbol)) =
            find_user_macro(self.model, module, target.annotations)
        {
            // Leave an ill-typed invocation and its pipeline untouched. A
            // valid expansion elsewhere can still change the next model.
            if !self
                .model
                .has_macro_body_errors(macro_implementation_symbol(self.model, macro_symbol))
                && !self.model.has_macro_invocation_errors(annotation.span)
            {
                self.push_invocation(module, text, target, annotation, macro_symbol);
            }
            return true;
        }
        false
    }

    fn visit_statement(&mut self, module: ModuleId, text: &str, statement: &Statement) {
        let target = statement_target(statement);
        if self.visit_annotated_target(module, text, &target) {
            return;
        }
        match &statement.kind {
            StmtKind::Block(block) => self.visit_block(module, text, block),
            StmtKind::Decl(declaration) => self.visit_declaration(module, text, declaration),
            StmtKind::If(if_stmt) => {
                self.visit_statement(module, text, &if_stmt.then_branch);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.visit_statement(module, text, else_branch);
                }
            }
            StmtKind::While(while_stmt) => {
                self.visit_statement(module, text, &while_stmt.body);
            }
            StmtKind::DoWhile(do_while) => {
                self.visit_statement(module, text, &do_while.body);
            }
            StmtKind::For(for_stmt) => {
                self.visit_statement(module, text, &for_stmt.body);
            }
            StmtKind::ForIn(for_in) => {
                self.visit_statement(module, text, &for_in.body);
            }
            StmtKind::ForOf(for_of) => {
                self.visit_statement(module, text, &for_of.body);
            }
            StmtKind::Try(try_stmt) => {
                self.visit_block(module, text, &try_stmt.body);
                for catch in &try_stmt.catches {
                    self.visit_block(module, text, &catch.body);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.visit_block(module, text, finally);
                }
            }
            _ => {}
        }
    }

    fn visit_block(&mut self, module: ModuleId, text: &str, block: &BlockStmt) {
        for statement in &block.statements {
            self.visit_statement(module, text, statement);
        }
    }

    fn visit_declaration(&mut self, module: ModuleId, text: &str, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => {
                if let Some(body) = &function.body {
                    self.visit_block(module, text, body);
                }
            }
            Declaration::Class(class) => {
                for member in &class.members {
                    self.visit_class_member(module, text, member);
                }
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    self.visit_interface_member(module, text, member);
                }
            }
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    match item {
                        NamespaceItem::Statement(statement) => {
                            self.visit_statement(module, text, statement);
                        }
                        NamespaceItem::Import(import) => self.visit_import(module, text, import),
                        NamespaceItem::Export(export) => self.visit_export(module, text, export),
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.visit_statement(module, text, statement);
                }
            }
            _ => {}
        }
    }

    fn visit_class_member(&mut self, module: ModuleId, text: &str, member: &ClassMember) {
        if let Some(target) = class_member_target(member) {
            if self.visit_annotated_target(module, text, &target) {
                return;
            }
        }
        match member {
            ClassMember::Method {
                body: Some(body), ..
            }
            | ClassMember::Getter {
                body: Some(body), ..
            }
            | ClassMember::Setter {
                body: Some(body), ..
            }
            | ClassMember::Constructor {
                body: Some(body), ..
            } => {
                self.visit_block(module, text, body);
            }
            ClassMember::StaticBlock { body, .. } => {
                self.visit_block(module, text, body);
            }
            _ => {}
        }
    }

    fn visit_interface_member(&mut self, module: ModuleId, text: &str, member: &InterfaceMember) {
        let target = interface_member_target(member);
        if self.visit_annotated_target(module, text, &target) {
            return;
        }
        match member {
            InterfaceMember::Method {
                body: Some(body), ..
            }
            | InterfaceMember::Getter {
                body: Some(body), ..
            }
            | InterfaceMember::Setter {
                body: Some(body), ..
            } => self.visit_block(module, text, body),
            _ => {}
        }
    }

    fn push_invocation(
        &mut self,
        module: ModuleId,
        text: &str,
        target: &TargetNode<'_>,
        annotation: &Annotation,
        macro_symbol: SymbolId,
    ) {
        let text_start = annotation.span.end.min(text.len() as u32);
        let rewrite_end = extend_trailing_semicolon(text, target.span.end);
        let remaining_annotations: Vec<&Annotation> = target
            .annotations
            .iter()
            .filter(|item| item.span.start >= annotation.span.end)
            .collect();
        let has_remaining_annotations = !remaining_annotations.is_empty();
        let has_pending_user_macro = remaining_annotations
            .iter()
            .any(|item| resolve_macro_symbol(self.model, module, item).is_some());
        let remaining_prefix = if has_remaining_annotations {
            let last_annotation_end = target
                .annotations
                .last()
                .map(|item| item.span.end)
                .unwrap_or(annotation.span.end)
                .max(annotation.span.end)
                .min(text.len() as u32);
            let start = annotation.span.end.min(text.len() as u32);
            let prefix_end = extend_whitespace(text, last_annotation_end);
            text.get(start as usize..prefix_end as usize)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };
        let source = self.model.sources().get(target.span.source);
        let target_value = build_target_value(source, module, target, text_start, rewrite_end);
        let module_level = self
            .model
            .modules()
            .module(module)
            .ast
            .items
            .iter()
            .any(|item| {
                let span = match item {
                    ModuleItem::Statement(statement) => statement.span,
                    ModuleItem::Import(import) => import.span,
                    ModuleItem::Export(export) => export.span,
                    ModuleItem::ExportDefault(default) => default.span,
                };
                span.start >= annotation.span.start && span.end <= target.span.end
            });
        self.invocations.push(MacroInvocation {
            module,
            module_level,
            member_container: match target.kind {
                Kind::ClassFieldDeclaration
                | Kind::ClassMethodDeclaration
                | Kind::ClassGetterDeclaration
                | Kind::ClassSetterDeclaration
                | Kind::ClassConstructorDeclaration => Some("class"),
                Kind::InterfaceFieldDeclaration
                | Kind::InterfaceMethodDeclaration
                | Kind::InterfaceGetterDeclaration
                | Kind::InterfaceSetterDeclaration
                | Kind::InterfaceCallSignature
                | Kind::InterfaceConstructSignature => Some("interface"),
                _ => None,
            },
            annotation_span: annotation.span,
            rewrite_start: annotation.span.start,
            rewrite_end,
            remaining_prefix,
            has_pending_user_macro,
            macro_symbol,
            target_value,
            args: annotation
                .arguments
                .as_ref()
                .map(|arguments| {
                    arguments
                        .iter()
                        .filter_map(|argument| argument.as_expr().map(|expr| (expr, argument)))
                        .map(|(expr, argument)| Argument {
                            is_spread: argument.is_spread(),
                            expr: expr.clone(),
                            span: argument.span(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
}

/// Resolves an annotation name to a non-stdlib `SymbolKind::Macro` symbol.
fn find_user_macro<'a>(
    model: &SemanticModel,
    module: ModuleId,
    annotations: &'a [Annotation],
) -> Option<(&'a Annotation, SymbolId)> {
    annotations.iter().find_map(|annotation| {
        let symbol = resolve_macro_symbol(model, module, annotation)?;
        Some((annotation, symbol))
    })
}

fn resolve_macro_symbol(
    model: &SemanticModel,
    module: ModuleId,
    annotation: &Annotation,
) -> Option<SymbolId> {
    let scope = *model.analysis().module_scopes.get(&module)?;
    let parts = &annotation.name.parts;
    let first = parts.first()?;
    let mut symbol = model.symbols().lookup_value(scope, &first.name)?;
    for part in &parts[1..] {
        symbol = model
            .symbols()
            .lookup_member_in_namespace(symbol, &part.name)?;
    }
    let declared = model.symbols().symbol(symbol);
    if declared.kind != SymbolKind::Macro {
        return None;
    }
    if model.modules().module(declared.module).is_stdlib {
        return None;
    }
    Some(symbol)
}

fn extend_whitespace(text: &str, start: u32) -> u32 {
    let bytes = text.as_bytes();
    let mut index = (start as usize).min(bytes.len());
    while matches!(bytes.get(index), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        index += 1;
    }
    index as u32
}

fn extend_trailing_semicolon(text: &str, end: u32) -> u32 {
    let bytes = text.as_bytes();
    let mut index = (end as usize).min(bytes.len());
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if bytes.get(index) == Some(&b';') {
        (index + 1) as u32
    } else {
        end
    }
}

/// Evaluates every invocation and produces byte-range edits for the changed
/// modules.
pub(crate) fn evaluate_invocations(
    model: &SemanticModel,
    invocations: Vec<MacroInvocation>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<SourceEdit> {
    if invocations.is_empty() {
        return Vec::new();
    }

    let mut argument_counts = Vec::with_capacity(invocations.len());
    let mut expressions = Vec::new();
    for invocation in &invocations {
        argument_counts.push(invocation.args.len());
        expressions.extend(
            invocation
                .args
                .iter()
                .map(|arg| (invocation.module, &arg.expr)),
        );
    }
    let (program, lowered_expressions) = tsp_ir::lower::lower_standalone_exprs(model, &expressions);
    let mut lowered_expressions = lowered_expressions.into_iter();
    let lowered_args: Vec<Vec<tsp_ir::CoreExpr>> = argument_counts
        .into_iter()
        .map(|count| lowered_expressions.by_ref().take(count).collect())
        .collect();
    let macro_functions: HashMap<_, _> = program
        .functions
        .iter()
        .filter(|function| function.is_macro)
        .filter_map(|function| function.symbol.map(|symbol| (symbol, function.id)))
        .collect();
    let target = model.modules().target;
    let semantic_model = std::sync::Arc::new(model.clone());
    let reserved_names = Rc::new(RefCell::new(
        model
            .symbols()
            .iter_symbols()
            .filter(|symbol| !model.modules().module(symbol.module).is_stdlib)
            .map(|symbol| symbol.name.clone())
            .collect(),
    ));

    let mut edits = Vec::with_capacity(invocations.len());
    let mut synthetic_imports: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut synthetic_exports: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut source_files: HashMap<ModuleId, Arc<SourceFileSnapshot>> = HashMap::new();
    for (invocation, arg_exprs) in invocations.into_iter().zip(lowered_args) {
        let path = model.modules().module(invocation.module).path.clone();
        let implementation_symbol = macro_implementation_symbol(model, invocation.macro_symbol);
        let Some(&func_id) = macro_functions.get(&implementation_symbol) else {
            diagnostics.push(
                Diagnostic::error("macro has no implementation body")
                    .with_code("E5002")
                    .with_primary(invocation.annotation_span, "macro expansion failed"),
            );
            edits.push(removal_edit(&invocation, path));
            continue;
        };

        let source_file = source_files
            .entry(invocation.module)
            .or_insert_with(|| {
                let loaded = model.modules().module(invocation.module);
                Arc::new(
                    SourceFileSnapshot::new(
                        model.sources().get(loaded.source_id).clone(),
                        loaded.ast.clone(),
                    )
                    .with_module(invocation.module),
                )
            })
            .clone();
        let type_checker = TypeCheckerSnapshot::new(semantic_model.clone(), invocation.module);
        let mut evaluator = Evaluator::new(&program);
        evaluator.set_macro_host(Some(
            MacroHost::new(target, invocation.annotation_span)
                .with_source_file(source_file)
                .with_type_checker(type_checker),
        ));
        evaluator.set_ast_factory_context(AstFactoryContext::for_expansion(
            u64::from(invocation.annotation_span.start),
            Rc::clone(&reserved_names),
        ));
        let mut call_args = Vec::with_capacity(arg_exprs.len() + 1);
        call_args.push(invocation.target_value.clone());

        let mut failed = None;
        for (arg, expr) in invocation.args.iter().zip(&arg_exprs) {
            match evaluator.eval_expr_in_module(invocation.module, expr) {
                Ok(value) => {
                    if arg.is_spread {
                        match spread_macro_argument(value) {
                            Ok(values) => call_args.extend(values),
                            Err(message) => {
                                failed = Some(message);
                                break;
                            }
                        }
                    } else {
                        call_args.push(value);
                    }
                }
                Err(error) => {
                    failed = Some(error.to_string());
                    break;
                }
            }
        }

        if let Some(error) = failed {
            diagnostics.extend(evaluator.take_macro_diagnostics());
            diagnostics.push(
                Diagnostic::error(format!("macro expansion failed: {error}"))
                    .with_code("E5002")
                    .with_primary(invocation.annotation_span, "macro expansion failed"),
            );
            edits.push(removal_edit(&invocation, path));
            continue;
        }

        let result = evaluator.call_function(func_id, call_args);
        diagnostics.extend(evaluator.take_macro_diagnostics());

        let rendered = result
            .map_err(|error| format!("macro expansion failed: {error}"))
            .and_then(|value| render_macro_result_info(&invocation.target_value, &value));

        match rendered {
            Ok(rendered) => {
                if rendered.multi_node && invocation.has_pending_user_macro {
                    diagnostics.push(
                        Diagnostic::error(
                            "macro returned multiple nodes while another macro remains on the same target",
                        )
                        .with_code("E5005")
                        .with_primary(
                            invocation.annotation_span,
                            "multi-node macro result cannot be piped to another macro",
                        ),
                    );
                    edits.push(removal_edit(&invocation, path));
                } else {
                    let def_module = model.symbols().symbol(implementation_symbol).module;
                    let target_path = model.modules().module(invocation.module).path.clone();
                    let def_path = model.modules().module(def_module).path.clone();
                    let hygienized = super::hygiene::hygienize(
                        model,
                        def_module,
                        invocation.module,
                        invocation.annotation_span.start,
                        invocation.module_level,
                        invocation.member_container,
                        &rendered.rendered,
                    );
                    let specifier = super::hygiene::relative_specifier(&target_path, &def_path);
                    for reference in &hygienized.free_refs {
                        let type_prefix = if reference.type_only { "type " } else { "" };
                        let name = &reference.name;
                        let alias = &reference.alias;
                        // Even within one module, use a linked alias rather than
                        // an eager initializer: this preserves live values, dual
                        // type/value names, and generic aliases without copying them.
                        let import = if reference.already_exported {
                            format!("{name} as {alias}")
                        } else {
                            synthetic_exports
                                .entry(def_path.clone())
                                .or_default()
                                .push(format!("export {type_prefix}{{ {name} as {alias} }};"));
                            alias.clone()
                        };
                        synthetic_imports
                            .entry(target_path.clone())
                            .or_default()
                            .push(format!(
                                "import {type_prefix}{{ {import} }} from {specifier:?};"
                            ));
                    }
                    let replacement =
                        with_remaining_prefix(hygienized.rendered, &invocation.remaining_prefix);
                    edits.push(SourceEdit {
                        path,
                        start: invocation.rewrite_start,
                        end: invocation.rewrite_end,
                        replacement,
                    });
                }
            }
            Err(message) => {
                diagnostics.push(
                    Diagnostic::error(message)
                        .with_code("E5002")
                        .with_primary(invocation.annotation_span, "macro expansion failed"),
                );
                edits.push(removal_edit(&invocation, path));
            }
        }
    }
    for (path, mut lines) in synthetic_imports {
        lines.sort();
        lines.dedup();
        if let Some(text) = module_texts_for_edit(model, &path) {
            edits.push(SourceEdit {
                path,
                start: 0,
                end: 0,
                replacement: format!("{}\n", lines.join("\n")).into(),
            });
            let _ = text;
        }
    }
    for (path, mut lines) in synthetic_exports {
        lines.sort();
        lines.dedup();
        if let Some(text) = module_texts_for_edit(model, &path) {
            edits.push(SourceEdit {
                path,
                start: text.len() as u32,
                end: text.len() as u32,
                replacement: format!("\n{}\n", lines.join("\n")).into(),
            });
        }
    }
    edits
}

/// Follows a declaration-file macro symbol to the `.tsp` implementation body.
///
/// Type checking deliberately keeps call sites bound to the contract symbol.
/// Macro expansion is a Layer-2 operation, so evaluation and hygiene use the
/// linked implementation symbol instead.
fn macro_implementation_symbol(model: &SemanticModel, symbol: SymbolId) -> SymbolId {
    let mut current = symbol;
    while let Some(link) = model.implementation_for_symbol(current) {
        if link.target_symbol == current {
            break;
        }
        current = link.target_symbol;
    }
    current
}

fn module_texts_for_edit<'a>(model: &'a SemanticModel, path: &str) -> Option<&'a str> {
    model
        .modules()
        .iter()
        .find(|module| module.path == path)
        .map(|module| model.sources().get(module.source_id).text())
}

/// Expands one spread annotation argument with the iterable cases accepted by
/// semantic spread checking. Do not silently turn an unsupported value into a
/// single ordinary argument.
fn spread_macro_argument(value: RuntimeValue) -> Result<Vec<RuntimeValue>, String> {
    match value {
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => Ok(items.borrow().clone()),
        RuntimeValue::String(text) => Ok(text
            .chars()
            .map(|ch| RuntimeValue::String(ch.to_string()))
            .collect()),
        other => Err(format!(
            "cannot spread {} value as a macro argument",
            other.type_name()
        )),
    }
}

fn removal_edit(invocation: &MacroInvocation, path: String) -> SourceEdit {
    SourceEdit {
        path,
        start: invocation.annotation_span.start,
        end: invocation.annotation_span.end,
        replacement: RenderedText::default(),
    }
}

fn with_remaining_prefix(mut rendered: RenderedText, prefix: &str) -> RenderedText {
    if rendered.text.is_empty() || prefix.is_empty() {
        return rendered;
    }
    let trimmed_prefix = prefix.trim_start();
    if !trimmed_prefix.is_empty() && rendered.text.trim_start().starts_with(trimmed_prefix) {
        return rendered;
    }
    rendered.text.insert_str(0, prefix);
    for origin in &mut rendered.origins {
        origin.offset += prefix.len() as u32;
    }
    rendered
}
