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
use tsp_syntax::ast::{BlockStmt, ModuleItem, Parameter, SourceFile, StmtKind};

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
    throw_bodies: &mut HashMap<Span, Vec<TypeId>>,
) {
    let mut flow = FunctionFlow {
        context,
        diagnostics,
        inferred,
        throw_bodies,
        inference: false,
        record_body: false,
        is_async: true,
        sync_only: false,
        symbol: None,
        declared_error: None,
        span: file.span,
        name: "<module>".to_string(),
        saw_rejection_source: false,
        catch_spans: Vec::new(),
    };
    let rejects = flow.module_items(&file.items);
    flow.finish(rejects);
    // Top-level synchronous throws (`throw` and calls to `@Throws` functions)
    // must be caught; top-level `await` rejections keep their established
    // inference-only behavior. A second sync-only pass isolates the former.
    let mut sync_flow = FunctionFlow {
        context,
        diagnostics,
        inferred,
        throw_bodies,
        inference: false,
        record_body: false,
        is_async: true,
        sync_only: true,
        symbol: None,
        declared_error: None,
        span: file.span,
        name: "<module>".to_string(),
        saw_rejection_source: false,
        catch_spans: Vec::new(),
    };
    let sync_rejects = sync_flow.module_items(&file.items);
    sync_flow.finish(sync_rejects);
}

/// Runs one read-only throws-inference sweep over every function-like body in
/// `file`. Diagnostics are suppressed; the caller consumes `throw_bodies` to
/// grow inferred contracts until a fixed point is reached.
pub(crate) fn infer_module(
    context: &FlowContext<'_>,
    file: &SourceFile,
    throw_bodies: &mut HashMap<Span, Vec<TypeId>>,
) {
    let mut inferred = HashMap::new();
    let mut diagnostics = DiagnosticBag::new();
    let mut flow = FunctionFlow {
        context,
        diagnostics: &mut diagnostics,
        inferred: &mut inferred,
        throw_bodies,
        inference: true,
        record_body: false,
        is_async: true,
        sync_only: false,
        symbol: None,
        declared_error: None,
        span: file.span,
        name: "<module>".to_string(),
        saw_rejection_source: false,
        catch_spans: Vec::new(),
    };
    let rejects = flow.module_items(&file.items);
    flow.finish(rejects);
}

/// Metadata describing one function-like body for flow analysis.
struct FunctionSpec {
    is_async: bool,
    symbol: Option<SymbolId>,
    declared_error: Option<TypeId>,
    has_parameter_throws: bool,
    span: Span,
    name: String,
}

/// Rejection-tracking state for one function body.
struct FunctionFlow<'a, 'c> {
    context: &'a FlowContext<'c>,
    diagnostics: &'a mut DiagnosticBag,
    inferred: &'a mut HashMap<SymbolId, Vec<TypeId>>,
    throw_bodies: &'a mut HashMap<Span, Vec<TypeId>>,
    inference: bool,
    record_body: bool,
    is_async: bool,
    /// Module-level pass that only tracks synchronous throw sources so
    /// `await` rejections are not reported as top-level errors.
    sync_only: bool,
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
    throw_bodies: &mut HashMap<Span, Vec<TypeId>>,
    inference: bool,
    spec: FunctionSpec,
    body: impl FnOnce(&mut FunctionFlow<'_, 'c>) -> Vec<TypeId>,
) {
    let mut flow = FunctionFlow {
        context,
        diagnostics,
        inferred,
        throw_bodies,
        inference,
        record_body: true,
        is_async: spec.is_async,
        sync_only: false,
        symbol: spec.symbol,
        declared_error: spec.declared_error,
        span: spec.span,
        name: spec.name,
        saw_rejection_source: spec.has_parameter_throws,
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
            &mut *self.throw_bodies,
            self.inference,
            spec,
            body,
        );
    }

    /// Emits end-of-function diagnostics and records the unhandled rejection
    /// union for named functions.
    fn finish(mut self, mut rejects: Vec<TypeId>) {
        rejects.sort_unstable();
        rejects.dedup();
        if self.inference {
            if self.record_body && !self.is_async {
                self.throw_bodies
                    .entry(self.span)
                    .or_default()
                    .extend(rejects);
            }
            return;
        }
        if self.is_async {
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
        } else {
            let declared = self.declared_error.unwrap_or(TypeId::NEVER);
            for member in &rejects {
                if declared != TypeId::NEVER && self.context.is_assignable(*member, declared) {
                    continue;
                }
                let message = format!(
                    "unhandled thrown error `{}` in `{}` is not covered by its `@Throws` declaration",
                    self.context.display(*member),
                    self.name,
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4031",
                    message,
                    self.span,
                    if declared == TypeId::NEVER {
                        "add a matching `@Throws(...)` annotation"
                    } else {
                        "thrown error escapes the declared `@Throws` set"
                    },
                );
            }
        }
        if self.sync_only && self.symbol.is_none() && self.name == "<module>" {
            for member in &rejects {
                let message = format!(
                    "unhandled error `{}` at module top level",
                    self.context.display(*member)
                );
                self.context.error(
                    &mut *self.diagnostics,
                    "E4033",
                    message,
                    self.span,
                    "wrap this operation in `try`/`catch`",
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

    fn module_items(&mut self, items: &[ModuleItem]) -> Vec<TypeId> {
        let mut rejects = Vec::new();
        for item in items {
            match item {
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
                ModuleItem::ExportDefault(default) => {
                    self.expr(&default.expr, &mut rejects);
                }
                ModuleItem::Statement(statement) => {
                    self.statement(statement, &mut rejects);
                }
            }
        }
        rejects
    }

    pub(super) fn block(&mut self, block: &BlockStmt) -> Vec<TypeId> {
        let mut rejects = Vec::new();
        self.block_into(block, &mut rejects);
        rejects
    }

    pub(super) fn block_into(&mut self, block: &BlockStmt, rejects: &mut Vec<TypeId>) {
        let mut scope_throws = Vec::new();
        for statement in &block.statements {
            self.statement(statement, rejects);
            if let StmtKind::Variable(variable) = &statement.kind {
                if variable.kind == tsp_syntax::ast::VariableKind::Using && !variable.is_await {
                    if let Some(default) = &variable.default {
                        if let Some(ty) = self.context.expr_type(default) {
                            let throws = self.context.dispose_throws(ty);
                            if throws != TypeId::NEVER
                                && throws != TypeId::ERROR
                                && throws != TypeId::UNKNOWN
                            {
                                scope_throws.push(throws);
                            }
                        }
                    }
                }
            }
        }
        if !scope_throws.is_empty() {
            self.saw_rejection_source = true;
            rejects.extend(scope_throws);
        }
    }

    pub(super) fn callable_throws_from_type(&self, ty: TypeId) -> TypeId {
        let mut errors = Vec::new();
        self.collect_callable_throws(ty, &mut errors, 0);
        let arena = self.context.arena();
        match errors.as_slice() {
            [] => TypeId::NEVER,
            [only] => *only,
            _ => arena.lookup_union(&errors).unwrap_or(TypeId::UNKNOWN),
        }
    }

    fn collect_callable_throws(&self, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
        if depth > 32 {
            return;
        }
        let arena = self.context.arena();
        match arena.get(ty) {
            crate::ty::Type::Callable(callable) => {
                if callable.throws != TypeId::NEVER {
                    out.push(callable.throws);
                }
            }
            crate::ty::Type::OverloadSet(signatures) => {
                for &signature in signatures {
                    self.collect_callable_throws(signature, out, depth + 1);
                }
            }
            crate::ty::Type::Union(items) | crate::ty::Type::Intersection(items) => {
                for &item in items {
                    if !matches!(
                        arena.get(item),
                        crate::ty::Type::Null | crate::ty::Type::Undefined
                    ) {
                        self.collect_callable_throws(item, out, depth + 1);
                    }
                }
            }
            crate::ty::Type::Nominal { symbol, args } => {
                let _ = args;
                if let Some(signatures) = self.context.registry().call_signatures(*symbol) {
                    for signature in signatures {
                        if signature.throws != TypeId::NEVER {
                            out.push(signature.throws);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Throws accepted in the body of a declaration. Parameter-polymorphic
    /// errors (`@Throws(fn)`) are concrete here only for the declaration's
    /// authored callback type; call sites instantiate the actual callback.
    pub(super) fn body_throws_from_type(&self, ty: TypeId) -> TypeId {
        let arena = self.context.arena();
        let mut errors = Vec::new();
        self.collect_body_throws(ty, &mut errors, 0);
        match errors.as_slice() {
            [] => TypeId::NEVER,
            [only] => *only,
            _ => arena.lookup_union(&errors).unwrap_or(TypeId::UNKNOWN),
        }
    }

    fn collect_body_throws(&self, ty: TypeId, errors: &mut Vec<TypeId>, depth: u32) {
        if depth > 32 {
            return;
        }
        let arena = self.context.arena();
        match arena.get(ty) {
            crate::ty::Type::Callable(callable) => {
                self.collect_body_throws_from_callable(callable, errors);
            }
            crate::ty::Type::OverloadSet(signatures) => {
                for &signature in signatures {
                    self.collect_body_throws(signature, errors, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn collect_body_throws_from_callable(
        &self,
        callable: &crate::ty::CallableType,
        errors: &mut Vec<TypeId>,
    ) {
        if callable.throws != TypeId::NEVER {
            errors.push(callable.throws);
        }
        for &index in &callable.throws_params {
            if let Some(param) = callable.params.get(index) {
                let throws = self.callable_throws_from_type(param.ty);
                if throws != TypeId::NEVER {
                    errors.push(throws);
                }
            }
        }
    }

    pub(super) fn symbol_throws(&self, symbol: Option<SymbolId>) -> TypeId {
        let Some(symbol) = symbol else {
            return TypeId::NEVER;
        };
        self.context
            .symbol_value_type(symbol)
            .map(|ty| self.body_throws_from_type(ty))
            .unwrap_or(TypeId::NEVER)
    }

    pub(super) fn member_throws(&self, owner: SymbolId, member: &str) -> TypeId {
        let Some(sig) = self.context.registry().member(owner, member) else {
            return TypeId::NEVER;
        };
        let mut members = Vec::new();
        for overload in &sig.overloads {
            let throws = self.body_throws_from_type(overload.ty);
            if throws != TypeId::NEVER {
                members.push(throws);
            }
        }
        if !members.is_empty() {
            let arena = self.context.arena();
            return match members.as_slice() {
                [only] => *only,
                _ => arena.lookup_union(&members).unwrap_or(TypeId::UNKNOWN),
            };
        }
        if sig.read_throws != TypeId::NEVER {
            sig.read_throws
        } else {
            sig.write_throws
        }
    }

    pub(super) fn member_overload_throws(
        &self,
        owner: SymbolId,
        member: &str,
        index: usize,
    ) -> TypeId {
        let Some(signal) = self.context.registry().member(owner, member) else {
            return TypeId::NEVER;
        };
        let Some(overload) = signal.overloads.get(index) else {
            return TypeId::NEVER;
        };
        self.body_throws_from_type(overload.ty)
    }

    pub(super) fn constructor_overload_throws(
        &self,
        owner: SymbolId,
        index: usize,
    ) -> Option<TypeId> {
        let class = self.context.registry().class(owner)?;
        let constructor = class.constructors.get(index)?;
        let mut members = Vec::new();
        self.collect_body_throws_from_callable(constructor, &mut members);
        let arena = self.context.arena();
        Some(match members.as_slice() {
            [] => TypeId::NEVER,
            [only] => *only,
            _ => arena.lookup_union(&members).unwrap_or(TypeId::UNKNOWN),
        })
    }

    /// Error set an instance field initializer must fit within. Field
    /// initializers run on every construction path, so an explicitly locked
    /// `never` constructor (or a constructor with no own throw contract)
    /// cannot absorb errors declared by another overload.
    pub(super) fn constructor_field_throws(&self, owner: SymbolId) -> TypeId {
        let Some(info) = self.context.registry().class(owner) else {
            return TypeId::NEVER;
        };
        let arena = self.context.arena();
        let mut members = Vec::new();
        for constructor in &info.constructors {
            let mut own = Vec::new();
            self.collect_body_throws_from_callable(constructor, &mut own);
            let throws = match own.as_slice() {
                [] => TypeId::NEVER,
                [only] => *only,
                _ => arena.lookup_union(&own).unwrap_or(TypeId::UNKNOWN),
            };
            if throws == TypeId::NEVER {
                return TypeId::NEVER;
            }
            members.push(throws);
        }
        match members.as_slice() {
            [] => TypeId::NEVER,
            [only] => *only,
            _ => arena.lookup_union(&members).unwrap_or(TypeId::UNKNOWN),
        }
    }

    pub(super) fn symbol_has_parameter_throws(&self, symbol: Option<SymbolId>) -> bool {
        symbol
            .and_then(|symbol| self.context.symbol_value_type(symbol))
            .is_some_and(|ty| self.context.callable_has_throws_params(ty))
    }

    pub(super) fn member_has_parameter_throws(
        &self,
        owner: Option<SymbolId>,
        member: &str,
    ) -> bool {
        owner
            .and_then(|owner| self.context.registry().member(owner, member))
            .is_some_and(|signature| {
                signature
                    .overloads
                    .iter()
                    .any(|overload| self.context.callable_has_throws_params(overload.ty))
            })
    }

    pub(super) fn constructor_has_parameter_throws(&self, owner: Option<SymbolId>) -> bool {
        owner
            .and_then(|owner| self.context.registry().class(owner))
            .is_some_and(|class| {
                class
                    .constructors
                    .iter()
                    .any(|constructor| !constructor.throws_params.is_empty())
            })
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
