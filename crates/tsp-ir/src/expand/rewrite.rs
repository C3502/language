//! Macro call discovery, annotation argument evaluation, and source rewrites.
//!
//! Input: a checked [`SemanticModel`] containing user macro declarations and
//! annotated declarations, class members, or statements.
//! Output: non-overlapping byte-range edits per module plus diagnostics from
//! macro evaluation.

use tsp_diagnostics::{Diagnostic, Span};
use tsp_sema::{ModuleId, SemanticModel, SymbolId, SymbolKind};
use tsp_syntax::ast::{
    Annotation, Argument, BlockStmt, ClassMember, Declaration, ModuleItem, NamespaceItem,
    Statement, StmtKind,
};

use super::ast_bridge::{
    build_target_value, class_member_target, render_macro_result, statement_target, TargetNode,
};
use crate::eval::exec::Evaluator;
use crate::eval::host::MacroHost;
use crate::lower::Lowerer;
use crate::RuntimeValue;

/// One pending user-macro invocation attached to an AST target.
pub(crate) struct MacroInvocation {
    pub module: ModuleId,
    pub annotation_span: Span,
    pub rewrite_start: u32,
    pub rewrite_end: u32,
    pub remaining_prefix: String,
    pub macro_symbol: SymbolId,
    pub target_value: RuntimeValue,
    pub args: Vec<Argument>,
}

/// One byte-range replacement in a module's source text.
#[derive(Clone, Debug)]
pub(crate) struct SourceEdit {
    pub path: String,
    pub start: u32,
    pub end: u32,
    pub replacement: String,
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
            if let ModuleItem::Statement(statement) = item {
                self.visit_statement(module, text, statement);
            }
        }
    }

    fn visit_statement(&mut self, module: ModuleId, text: &str, statement: &Statement) {
        let target = statement_target(statement);
        if let Some((annotation, macro_symbol)) =
            find_user_macro(self.model, module, target.annotations)
        {
            self.push_invocation(module, text, &target, annotation, macro_symbol);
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
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.visit_statement(module, text, statement);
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
            if let Some((annotation, macro_symbol)) =
                find_user_macro(self.model, module, target.annotations)
            {
                self.push_invocation(module, text, &target, annotation, macro_symbol);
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

    fn push_invocation(
        &mut self,
        module: ModuleId,
        text: &str,
        target: &TargetNode<'_>,
        annotation: &Annotation,
        macro_symbol: SymbolId,
    ) {
        let source = self.model.modules().module(module).source_id;
        let text_start = annotation.span.end.min(text.len() as u32);
        let rewrite_end = extend_trailing_semicolon(text, target.span.end);
        let has_remaining_annotations = target
            .annotations
            .iter()
            .any(|item| item.span.start >= annotation.span.end);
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
        let target_value = build_target_value(source, text, target, text_start, rewrite_end);
        self.invocations.push(MacroInvocation {
            module,
            annotation_span: annotation.span,
            rewrite_start: annotation.span.start,
            rewrite_end,
            remaining_prefix,
            macro_symbol,
            target_value,
            args: annotation.arguments.clone().unwrap_or_default(),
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

    let mut lowerer = Lowerer::for_expansion(model);
    let lowered_args: Vec<Vec<crate::CoreExpr>> = invocations
        .iter()
        .map(|invocation| {
            invocation
                .args
                .iter()
                .map(|arg| lowerer.lower_standalone_expr(invocation.module, &arg.expr))
                .collect()
        })
        .collect();
    let program = lowerer.into_program();
    let target = model.modules().target;

    let mut edits = Vec::with_capacity(invocations.len());
    for (invocation, arg_exprs) in invocations.into_iter().zip(lowered_args) {
        let path = model.modules().module(invocation.module).path.clone();
        let Some(func_id) = program
            .functions
            .iter()
            .find(|function| function.is_macro && function.symbol == Some(invocation.macro_symbol))
            .map(|function| function.id)
        else {
            diagnostics.push(
                Diagnostic::error("macro has no implementation body")
                    .with_code("E5002")
                    .with_primary(invocation.annotation_span, "macro expansion failed"),
            );
            edits.push(removal_edit(&invocation, path));
            continue;
        };

        let mut evaluator = Evaluator::new(&program);
        evaluator.set_macro_host(Some(MacroHost::new(target, invocation.annotation_span)));
        let mut call_args = Vec::with_capacity(arg_exprs.len() + 1);
        call_args.push(invocation.target_value.clone());

        let mut failed = None;
        for (arg, expr) in invocation.args.iter().zip(&arg_exprs) {
            match evaluator.eval_expr_in_module(invocation.module, expr) {
                Ok(value) => {
                    if arg.is_spread {
                        match value {
                            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                                call_args.extend(items);
                            }
                            other => call_args.push(other),
                        }
                    } else {
                        call_args.push(value);
                    }
                }
                Err(error) => {
                    failed = Some(error);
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
            .and_then(|value| render_macro_result(&invocation.target_value, &value));

        match rendered {
            Ok(rendered) => {
                let replacement = with_remaining_prefix(rendered, &invocation.remaining_prefix);
                edits.push(SourceEdit {
                    path,
                    start: invocation.rewrite_start,
                    end: invocation.rewrite_end,
                    replacement,
                });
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
    edits
}

fn removal_edit(invocation: &MacroInvocation, path: String) -> SourceEdit {
    SourceEdit {
        path,
        start: invocation.annotation_span.start,
        end: invocation.annotation_span.end,
        replacement: String::new(),
    }
}

fn with_remaining_prefix(rendered: String, prefix: &str) -> String {
    if rendered.is_empty() || prefix.is_empty() {
        return rendered;
    }
    let trimmed_prefix = prefix.trim_start();
    if !trimmed_prefix.is_empty() && rendered.trim_start().starts_with(trimmed_prefix) {
        return rendered;
    }
    format!("{prefix}{rendered}")
}
