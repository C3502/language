//! Promise rejection-flow analysis.
//!
//! Walks every function-like body (functions, methods, arrows, generators,
//! static blocks, and module top level) and tracks the rejection type `E` of
//! each awaited `Promise<T, E>`. `try`/`catch` clauses remove covered
//! rejections from the unhandled set; guarded catches remove nothing; unbound
//! or identifier catches remove everything remaining.
//!
//! After a function body finishes, the remaining rejection type is recorded in
//! `inferred_async_errors`, checked against an explicit `Promise<T, E>` return
//! annotation, and synchronous `catch` clauses in functions with no rejection
//! source are rejected.

use std::collections::HashMap;

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::{BlockStmt, ModuleItem, Parameter, SourceFile};

use crate::symbol::SymbolId;
use crate::ty::TypeId;

use super::{callable_return_type, promise_error_type, FlowContext};

mod declarations;
mod flow;

pub(crate) fn check_module(
    context: &FlowContext<'_>,
    file: &SourceFile,
    diagnostics: &mut DiagnosticBag,
    inferred: &mut HashMap<SymbolId, Vec<TypeId>>,
) {
    let mut flow = FunctionFlow {
        context,
        diagnostics,
        inferred,
        is_async: true,
        symbol: None,
        declared_error: None,
        span: file.span,
        name: "<module>".to_string(),
        saw_rejection_source: false,
        catch_spans: Vec::new(),
    };
    flow.module_items(&file.items);
    flow.finish(Vec::new());
}

/// Metadata describing one function-like body for flow analysis.
struct FunctionSpec {
    is_async: bool,
    symbol: Option<SymbolId>,
    declared_error: Option<TypeId>,
    span: Span,
    name: String,
}

/// Rejection-tracking state for one function body.
struct FunctionFlow<'a, 'c> {
    context: &'a FlowContext<'c>,
    diagnostics: &'a mut DiagnosticBag,
    inferred: &'a mut HashMap<SymbolId, Vec<TypeId>>,
    is_async: bool,
    symbol: Option<SymbolId>,
    declared_error: Option<TypeId>,
    span: Span,
    name: String,
    saw_rejection_source: bool,
    catch_spans: Vec<Span>,
}

fn analyze_function<'c>(
    context: &FlowContext<'c>,
    diagnostics: &mut DiagnosticBag,
    inferred: &mut HashMap<SymbolId, Vec<TypeId>>,
    spec: FunctionSpec,
    body: impl FnOnce(&mut FunctionFlow<'_, 'c>) -> Vec<TypeId>,
) {
    let mut flow = FunctionFlow {
        context,
        diagnostics,
        inferred,
        is_async: spec.is_async,
        symbol: spec.symbol,
        declared_error: spec.declared_error,
        span: spec.span,
        name: spec.name,
        saw_rejection_source: false,
        catch_spans: Vec::new(),
    };
    let rejects = body(&mut flow);
    flow.finish(rejects);
}

impl<'a, 'c> FunctionFlow<'a, 'c> {
    pub(super) fn analyze_child(
        &mut self,
        spec: FunctionSpec,
        body: impl FnOnce(&mut FunctionFlow<'_, 'c>) -> Vec<TypeId>,
    ) {
        analyze_function(
            self.context,
            &mut *self.diagnostics,
            &mut *self.inferred,
            spec,
            body,
        );
    }

    /// Emits end-of-function diagnostics and records the unhandled rejection
    /// union for named functions.
    fn finish(mut self, mut rejects: Vec<TypeId>) {
        rejects.sort_unstable();
        rejects.dedup();
        if let Some(declared) = self.declared_error {
            for member in &rejects {
                if self.context.is_assignable(*member, declared) {
                    continue;
                }
                let message = format!(
                    "unhandled rejection `{}` in `{}` is not assignable to declared error type `{}`",
                    self.context.display(*member),
                    self.name,
                    self.context.display(declared),
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4011",
                    message,
                    self.span,
                    "rejection escapes the declared `Promise` error type",
                );
            }
        }
        if !self.is_async && !self.saw_rejection_source {
            let spans = std::mem::take(&mut self.catch_spans);
            for span in spans {
                let message = format!(
                    "`catch` in synchronous function `{}` cannot observe promise rejections; use `try`/`finally` or mark the function `async`",
                    self.name
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4010",
                    message,
                    span,
                    "synchronous `catch` is not allowed",
                );
            }
        }
        if let Some(symbol) = self.symbol {
            self.inferred.entry(symbol).or_default().extend(rejects);
        }
    }

    fn module_items(&mut self, items: &[ModuleItem]) {
        for item in items {
            match item {
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
                ModuleItem::ExportDefault(default) => {
                    let mut rejects = Vec::new();
                    self.expr(&default.expr, &mut rejects);
                }
                ModuleItem::Statement(statement) => {
                    let mut rejects = Vec::new();
                    self.statement(statement, &mut rejects);
                }
            }
        }
    }

    pub(super) fn block(&mut self, block: &BlockStmt) -> Vec<TypeId> {
        let mut rejects = Vec::new();
        for statement in &block.statements {
            self.statement(statement, &mut rejects);
        }
        rejects
    }

    pub(super) fn block_into(&mut self, block: &BlockStmt, rejects: &mut Vec<TypeId>) {
        for statement in &block.statements {
            self.statement(statement, rejects);
        }
    }

    pub(super) fn declared_error_from_symbol(&self, symbol: Option<SymbolId>) -> Option<TypeId> {
        let symbol = symbol?;
        let callable = self.context.binding_type(symbol)?;
        let arena = self.context.arena();
        let ret = callable_return_type(arena, callable)?;
        promise_error_type(arena, ret)
    }

    pub(super) fn method_declared_error(
        &self,
        owner: Option<SymbolId>,
        method: &str,
        has_annotation: bool,
    ) -> Option<TypeId> {
        if !has_annotation {
            return None;
        }
        let owner = owner?;
        let sig = self.context.registry().member(owner, method)?;
        let arena = self.context.arena();
        let ret = callable_return_type(arena, sig.ty)?;
        promise_error_type(arena, ret)
    }

    pub(super) fn params(&mut self, params: &[Parameter]) {
        for param in params {
            if let Some(default) = &param.default {
                self.expr(default, &mut Vec::new());
            }
        }
    }
}
