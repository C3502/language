//! Arrow functions, generators, and callable-type helpers.

use std::collections::HashSet;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, BindingPattern, CatchBinding, Expr, ExprKind, Ident,
    Statement, StmtKind, ThrowStmt,
};
use tsp_syntax::visit::{walk_expr, walk_statement, Visitor};

use super::super::{
    CapabilityAnnotation, GeneratorContext, LocalBinding, ReturnContext, TypeChecker,
};
use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::ty::arena::{
    CallableParam, CallableType, CapabilityKey, TupleElementType, Type, TypeId,
};

impl<'a> TypeChecker<'a> {
    pub(super) fn check_arrow_fn(
        &mut self,
        arrow: &ArrowFnExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let expected_callable = expected.and_then(|ty| self.callable_of_type(ty));
        let expected_signature = expected_callable.as_ref().map(|callable| {
            (
                callable.params.clone(),
                callable.return_type,
                callable.is_async,
                callable.throws,
            )
        });
        if let Some((_, _, _, expected_throws)) = &expected_signature {
            // `error` is the wildcard produced for `@Forward` callback
            // parameters; it must not narrow the closure's inferred set.
            if *expected_throws != TypeId::ERROR {
                self.result
                    .closure_context_throws
                    .insert(arrow.span, *expected_throws);
            }
        }

        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;
        let (saved_narrowed, saved_mutations) = self.begin_nested_narrowing();
        let saved_yields = std::mem::take(&mut self.match_yields);
        let saved_initialized = self.initialized_snapshot();

        let outer_env = self.current_env_cloned();
        let (type_params, params) = match &arrow.params {
            ArrowFnParams::Ident(ident) => (Vec::new(), vec![ArrowParam::Simple(ident.clone())]),
            ArrowFnParams::List {
                type_params,
                params,
            } => (
                type_params.clone(),
                params
                    .iter()
                    .map(|param| ArrowParam::Full(Box::new(param.clone())))
                    .collect(),
            ),
        };

        let base_scope = if type_params.is_empty() {
            outer_env.scope
        } else {
            self.type_scope_for_params(&type_params, outer_env.scope)
        };
        let mut env = outer_env.clone();
        env.scope = base_scope;
        let type_param_symbols: Vec<SymbolId> = type_params
            .iter()
            .filter_map(|param| self.world.span_symbols.get(&param.name.span).copied())
            .collect();
        self.push_env(env.clone());
        self.push_locals();

        // The arrow's own trailing `with` clause decides which effect-row
        // variables its body may mention.
        let mut arrow_throws = TypeId::NEVER;
        let mut arrow_injects = Vec::new();
        let mut arrow_row_vars = Vec::new();
        if !arrow.with_effects.is_empty() {
            crate::ty::lower::TypeLowerer::new(self.analysis, self.world).merge_with_effects(
                &arrow.with_effects,
                &env,
                &mut arrow_throws,
                &mut arrow_injects,
                &mut arrow_row_vars,
            );
        }
        // A closure body can also mention effect-row variables declared by the
        // enclosing callable; its own `with` clause extends that set.
        let mut scope_row_vars = self.current_row_vars.clone();
        scope_row_vars.extend(arrow_row_vars.iter().copied());
        scope_row_vars.sort_unstable();
        scope_row_vars.dedup();
        let saved_row_vars = std::mem::replace(&mut self.current_row_vars, scope_row_vars);

        let bases: Vec<_> = params
            .iter()
            .enumerate()
            .map(|(index, param)| {
                let expected = expected_signature
                    .as_ref()
                    .and_then(|(params, _, _, _)| params.get(index));
                match param {
                    ArrowParam::Simple(_) => expected.map(|param| param.ty),
                    ArrowParam::Full(param) => param
                        .ty
                        .as_ref()
                        .map(|ty| self.lower_type_in(ty, &env))
                        .or_else(|| expected.map(|param| param.ty)),
                }
            })
            .collect();
        for (param, base) in params.iter().zip(&bases) {
            if let ArrowParam::Full(param) = param {
                let ty = self.parameter_binding_type(param, base.unwrap_or(TypeId::UNKNOWN));
                self.predeclare_parameter(param, ty);
            }
        }
        let mut callable_params = Vec::new();
        for (index, (param, base)) in params.iter().zip(bases).enumerate() {
            let expected_param = expected_signature
                .as_ref()
                .and_then(|(params, _, _, _)| params.get(index))
                .cloned();
            match param {
                ArrowParam::Simple(ident) => {
                    let ty = expected_param
                        .as_ref()
                        .map(|param| param.ty)
                        .unwrap_or(TypeId::UNKNOWN);
                    let is_optional = expected_param
                        .as_ref()
                        .is_some_and(|param| param.is_optional);
                    let is_rest = expected_param.as_ref().is_some_and(|param| param.is_rest);
                    let symbol = self
                        .symbol_at(ident.span)
                        .or_else(|| self.resolve_ident_name_symbol(ident));
                    self.record_binding(symbol, ty);
                    self.bind_local(
                        &ident.name,
                        LocalBinding {
                            symbol,
                            ty,
                            mutable: true,
                            initialized: true,
                        },
                    );
                    callable_params.push(CallableParam {
                        name: ident.name.clone(),
                        ty,
                        is_optional,
                        is_rest,
                    });
                    let _ = is_optional;
                }
                ArrowParam::Full(param) => {
                    let declared = self.with_sync_await_context(|checker| {
                        checker.check_parameter_default(param, base)
                    });
                    callable_params.push(CallableParam {
                        name: param_name(&param.pattern),
                        ty: declared,
                        is_optional: param.is_optional || param.default.is_some(),
                        is_rest: param.is_rest,
                    });
                }
            }
        }

        let annotation_return = arrow
            .return_type
            .as_ref()
            .map(|ty| self.lower_type_in(ty, &env));
        let expected_return = expected_signature.as_ref().map(|(_, ret, _, _)| *ret);
        let (body_expected, declared_return) = match (arrow.is_async, annotation_return) {
            (false, Some(annotation)) => (annotation, annotation),
            (false, None) => (
                expected_return
                    .filter(|ty| *ty != TypeId::UNKNOWN)
                    .unwrap_or(TypeId::UNKNOWN),
                TypeId::UNKNOWN,
            ),
            (true, Some(annotation)) if self.is_promise_type(annotation) => {
                let inner = self.unwrap_promise(annotation);
                (inner, annotation)
            }
            (true, Some(annotation)) => {
                let declared = self.wrap_promise(annotation);
                (annotation, declared)
            }
            (true, None) => {
                if let Some(expected) = expected_return {
                    if self.is_promise_type(expected) {
                        (self.unwrap_promise(expected), expected)
                    } else if expected != TypeId::UNKNOWN {
                        let declared = self.wrap_promise(expected);
                        (expected, declared)
                    } else {
                        (TypeId::UNKNOWN, TypeId::UNKNOWN)
                    }
                } else {
                    (TypeId::UNKNOWN, TypeId::UNKNOWN)
                }
            }
        };

        let body_expected = if body_expected == TypeId::UNKNOWN {
            None
        } else {
            Some(body_expected)
        };
        let declared_return = match &arrow.body {
            ArrowBody::Expr(inner) => {
                self.returns.push(ReturnContext {
                    body_return: TypeId::UNKNOWN,
                    is_constructor: false,
                    is_async: arrow.is_async,
                    inferred_returns: Vec::new(),
                    generator: None,
                });
                let result = self.check_expr(inner, body_expected);
                self.returns.pop();
                if annotation_return.is_none() && expected_return.is_none() {
                    if arrow.is_async {
                        self.wrap_promise(result)
                    } else {
                        result
                    }
                } else if annotation_return.is_none() {
                    if arrow.is_async {
                        if expected_return.is_some_and(|ty| self.is_promise_type(ty)) {
                            expected_return.unwrap_or_else(|| self.wrap_promise(result))
                        } else {
                            self.wrap_promise(result)
                        }
                    } else {
                        result
                    }
                } else {
                    declared_return
                }
            }
            ArrowBody::Block(block) => {
                self.returns.push(ReturnContext {
                    body_return: body_expected.unwrap_or(TypeId::UNKNOWN),
                    is_constructor: false,
                    is_async: arrow.is_async,
                    inferred_returns: Vec::new(),
                    generator: None,
                });
                self.push_locals();
                let tail = self.check_block_with_tail(block, body_expected);
                self.pop_locals();
                let collected = self
                    .returns
                    .pop()
                    .map_or_else(Vec::new, |context| context.inferred_returns);
                let mut returned = collected;
                if let Some(tail) = tail {
                    returned.push(tail);
                }
                let collected_union = if returned.is_empty() {
                    TypeId::VOID
                } else {
                    self.arena_mut().union(&returned)
                };
                let has_tail = tail.is_some();
                if let Some(expected) = body_expected {
                    if !has_tail
                        && !statement_returns_block(block)
                        && !self.accepts_no_return(expected)
                        && !return_types_satisfy(&returned, expected)
                    {
                        self.error("E3063", "not all code paths return a value", block.span);
                    }
                    if arrow.is_async && expected_return.is_none() {
                        self.wrap_promise(expected)
                    } else if declared_return == TypeId::UNKNOWN {
                        expected
                    } else {
                        declared_return
                    }
                } else if arrow.is_async {
                    let inner = if collected_union == TypeId::VOID {
                        TypeId::VOID
                    } else {
                        collected_union
                    };
                    self.wrap_promise(inner)
                } else {
                    collected_union
                }
            }
        };

        self.pop_locals();
        self.pop_env();
        self.in_trailing_closure = saved_trailing;
        self.finish_nested_narrowing(saved_narrowed, saved_mutations);
        self.restore_initialized(&saved_initialized);
        self.match_yields = saved_yields;

        // Parameter-level `@Forward` on an arrow parameter is recorded on the
        // closure's callable type so callers of the closure forward the
        // argument's unhandled errors and capabilities.
        let mut forward_indices = Vec::new();
        for (index, (param, lowered)) in params.iter().zip(&callable_params).enumerate() {
            if let ArrowParam::Full(ast_param) = param {
                let forward = self.annotation_forward_params(
                    std::slice::from_ref(ast_param.as_ref()),
                    std::slice::from_ref(lowered),
                );
                if forward.contains(&0) {
                    forward_indices.push(index);
                }
            }
        }

        // An inline closure has no declaration head of its own, so its
        // effect row is captured eagerly from the body for generic inference
        // (`Action<T with E>`). It is stored beside the closure type rather
        // than folded into the callable's public contract: an annotated
        // closure (`const f: Thunk = ...`) is still assignable to a callable
        // with a smaller declared contract because its requirements may be
        // satisfied lexically by an enclosing `@Provide`. The post-check
        // effects pass remains authoritative for diagnostics.
        let (scanned_throws, scanned_injects) = self.scan_closure_effects(match &arrow.body {
            ArrowBody::Block(block) => ClosureBody::Block(block),
            ArrowBody::Expr(expr) => ClosureBody::Expr(expr),
        });
        if !scanned_throws.is_empty() || !scanned_injects.is_empty() {
            let throws = if scanned_throws.is_empty() {
                TypeId::NEVER
            } else {
                self.arena_mut().union(&scanned_throws)
            };
            let row_ty = self.arena_mut().effect_row(crate::ty::arena::EffectRow {
                throws,
                injects: scanned_injects,
                row_vars: Vec::new(),
            });
            self.result.closure_rows.insert(arrow.span, row_ty);
        }
        if !arrow.with_effects.is_empty() {
            self.result
                .closure_declared_injects
                .insert(arrow.span, arrow_injects.clone());
        }
        let throws = arrow_throws;
        let injects = arrow_injects;
        let with_row_vars = arrow_row_vars;
        let callable = CallableType {
            is_constructor: false,
            is_async: arrow.is_async,
            type_params: type_param_symbols,
            params: callable_params,
            return_type: declared_return,
            throws,
            injects,
            throws_params: forward_indices.clone(),
            inject_params: forward_indices,
            with_row_vars,
        };
        let ty = self.arena_mut().intern(Type::Callable(callable));
        self.result.closure_types.insert(arrow.span, ty);
        self.current_row_vars = saved_row_vars;
        ty
    }

    /// Returns `ty` with an inline closure's eagerly scanned effect row
    /// merged into it, for generic argument inference only.
    pub(crate) fn attach_closure_row(&mut self, ty: TypeId, span: Span) -> TypeId {
        let Some(row_ty) = self.result.closure_rows.get(&span).copied() else {
            return ty;
        };
        let Some(callable) = self.callable_of_type(ty) else {
            return ty;
        };
        if callable.throws != TypeId::NEVER
            || !callable.injects.is_empty()
            || !callable.with_row_vars.is_empty()
        {
            return ty;
        }
        let Type::EffectRow(row) = self.arena().get(row_ty).clone() else {
            return ty;
        };
        let mut merged = callable;
        merged.throws = self.world.arena.union(&[merged.throws, row.throws]);
        merged.injects.extend(row.injects);
        crate::ty::arena::normalize_capabilities(&mut merged.injects);
        merged.with_row_vars.extend(row.row_vars);
        merged.with_row_vars.sort_unstable();
        merged.with_row_vars.dedup();
        self.arena_mut().intern(Type::Callable(merged))
    }

    /// Scans an already type-checked closure body for concrete effects it
    /// requests. Used only to infer effect-row generic arguments at call
    /// sites; the effects pass remains authoritative for diagnostics.
    pub(super) fn scan_closure_effects(
        &self,
        body: ClosureBody<'_>,
    ) -> (Vec<TypeId>, Vec<CapabilityKey>) {
        let mut scanner = ClosureEffectScanner {
            checker: self,
            module: self.module,
            handled: Vec::new(),
            offered: HashSet::new(),
            throws: Vec::new(),
            injects: Vec::new(),
        };
        match body {
            ClosureBody::Block(block) => scanner.visit_block(block),
            ClosureBody::Expr(expr) => scanner.visit_expr(expr),
        }
        (scanner.throws, scanner.injects)
    }

    pub(crate) fn accepts_no_return(&self, ty: TypeId) -> bool {
        ty == TypeId::VOID
            || ty == TypeId::UNDEFINED
            || ty == TypeId::UNKNOWN
            || ty == TypeId::NEVER
            || ty == TypeId::ERROR
            || self.is_assignable(TypeId::UNDEFINED, ty)
    }

    pub(super) fn check_generator_fn(
        &mut self,
        generator: &tsp_syntax::ast::GeneratorFnExpr,
    ) -> TypeId {
        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;
        let (saved_narrowed, saved_mutations) = self.begin_nested_narrowing();
        let saved_yields = std::mem::take(&mut self.match_yields);
        let saved_initialized = self.initialized_snapshot();
        let saved_classes = std::mem::take(&mut self.classes);
        let outer_env = self.current_env_cloned();
        let scope = if generator.type_params.is_empty() {
            outer_env.scope
        } else {
            self.type_scope_for_params(&generator.type_params, outer_env.scope)
        };
        let mut env = outer_env;
        env.scope = scope;
        self.push_env(env.clone());
        self.push_locals();
        let mut callable_params = Vec::new();
        let bases: Vec<_> = generator
            .params
            .iter()
            .map(|param| param.ty.as_ref().map(|ty| self.lower_type_in(ty, &env)))
            .collect();
        for (param, base) in generator.params.iter().zip(&bases) {
            let ty = self.parameter_binding_type(param, base.unwrap_or(TypeId::UNKNOWN));
            self.predeclare_parameter(param, ty);
        }
        for (param, base) in generator.params.iter().zip(bases) {
            let declared = self
                .with_sync_await_context(|checker| checker.check_parameter_default(param, base));
            callable_params.push(CallableParam {
                name: param_name(&param.pattern),
                ty: declared,
                is_optional: param.is_optional || param.default.is_some(),
                is_rest: param.is_rest,
            });
        }
        let annotation = generator
            .return_type
            .as_ref()
            .map(|ty| self.lower_type_in(ty, &env));
        let parts = annotation.and_then(|ty| self.generator_parts(ty));
        let (yield_type, body_return) = parts.unwrap_or((TypeId::UNKNOWN, TypeId::UNKNOWN));
        self.returns.push(ReturnContext {
            body_return,
            is_constructor: false,
            is_async: generator.is_async,
            inferred_returns: Vec::new(),
            generator: Some(GeneratorContext {
                yield_type,
                infer_yield: parts.is_none(),
                inferred_yields: Vec::new(),
            }),
        });
        self.check_block(&generator.body);
        let context = self.returns.pop().expect("active generator");
        let generator_context = context.generator.expect("generator context");
        let yielded = if generator_context.inferred_yields.is_empty() {
            yield_type
        } else {
            self.arena_mut().union(&generator_context.inferred_yields)
        };
        let returned = if !context.inferred_returns.is_empty() {
            self.arena_mut().union(&context.inferred_returns)
        } else if body_return == TypeId::UNKNOWN {
            TypeId::VOID
        } else {
            body_return
        };
        let return_type = self.generator_type(yielded, returned);
        self.pop_locals();
        self.pop_env();
        self.classes = saved_classes;
        self.in_trailing_closure = saved_trailing;
        self.finish_nested_narrowing(saved_narrowed, saved_mutations);
        self.restore_initialized(&saved_initialized);
        self.match_yields = saved_yields;
        let type_params = generator
            .type_params
            .iter()
            .filter_map(|param| self.world.span_symbols.get(&param.name.span).copied())
            .collect();
        let (scanned_throws, scanned_injects) =
            self.scan_closure_effects(ClosureBody::Block(&generator.body));
        if !scanned_throws.is_empty() || !scanned_injects.is_empty() {
            let throws = if scanned_throws.is_empty() {
                TypeId::NEVER
            } else {
                self.arena_mut().union(&scanned_throws)
            };
            let row_ty = self.arena_mut().effect_row(crate::ty::arena::EffectRow {
                throws,
                injects: scanned_injects,
                row_vars: Vec::new(),
            });
            self.result.closure_rows.insert(generator.span, row_ty);
        }
        let ty = self.arena_mut().intern(Type::Callable(CallableType {
            is_constructor: false,
            is_async: generator.is_async,
            type_params,
            params: callable_params,
            return_type,
            throws: TypeId::NEVER,
            injects: Vec::new(),
            throws_params: Vec::new(),
            inject_params: Vec::new(),
            with_row_vars: Vec::new(),
        }));
        self.result.closure_types.insert(generator.span, ty);
        ty
    }

    pub(super) fn spread_element_types(&mut self, ty: TypeId, span: Span) -> Vec<TypeId> {
        match self.arena().get(ty).clone() {
            Type::Tuple { elements, .. } => elements
                .into_iter()
                .map(|element| {
                    if element.is_rest {
                        self.arena()
                            .array_element(element.ty)
                            .unwrap_or(TypeId::UNKNOWN)
                    } else {
                        element.ty
                    }
                })
                .collect(),
            _ => {
                if let Some(element) = self.array_element_of(ty) {
                    vec![element]
                } else if self.is_string_like(ty) {
                    vec![self.string_type()]
                } else if ty == TypeId::UNKNOWN || ty == TypeId::ERROR {
                    vec![ty]
                } else {
                    let display = self.display(ty);
                    self.error(
                        "E3057",
                        format!("type `{display}` is not iterable in a spread position"),
                        span,
                    );
                    vec![TypeId::ERROR]
                }
            }
        }
    }

    /// Returns a callable view of `ty`, looking through callable interfaces.
    pub(crate) fn callable_of_type(&mut self, ty: TypeId) -> Option<CallableType> {
        match self.arena().get(ty).clone() {
            Type::Callable(callable) => Some(callable),
            Type::Nominal { symbol, args } => {
                let signatures = self.world.registry.call_signatures(symbol)?.to_vec();
                let signature = signatures.first()?.clone();
                let subst = self.nominal_subst(symbol, &args);
                let substituted = self.substitute_callable(signature, &subst);
                Some(substituted)
            }
            Type::Intersection(members) => {
                for member in members {
                    if let Some(callable) = self.callable_of_type(member) {
                        return Some(callable);
                    }
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn substitute_callable(
        &mut self,
        callable: CallableType,
        subst: &std::collections::HashMap<SymbolId, TypeId>,
    ) -> CallableType {
        crate::ty::lower::substitute_callable(&mut self.world.arena, &callable, subst)
    }
}

/// One arrow parameter before binding.
enum ArrowParam {
    Simple(Ident),
    Full(Box<tsp_syntax::ast::Parameter>),
}

pub(super) fn param_name(pattern: &BindingPattern) -> String {
    match pattern {
        BindingPattern::Ident { name, .. } => name.name.clone(),
        BindingPattern::Array { .. } => String::new(),
    }
}

pub(super) fn tuple_expected_at(elements: &[TupleElementType], position: usize) -> Option<TypeId> {
    if let Some(element) = elements.get(position) {
        if element.is_rest {
            return None;
        }
        return Some(element.ty);
    }
    let rest = elements.iter().find(|element| element.is_rest)?;
    if rest.is_rest {
        // Rest element types are array-like; element lookup needs the arena,
        // so callers fall back to synthesizing when this returns None.
        return None;
    }
    Some(rest.ty)
}

fn statement_returns_block(block: &tsp_syntax::ast::BlockStmt) -> bool {
    super::super::stmt::block_returns(block)
}

/// Returns whether `block` ends with a `yield` statement delivering to the
/// enclosing match arm.
pub(super) fn block_definitely_yields(block: &tsp_syntax::ast::BlockStmt) -> bool {
    for statement in &block.statements {
        if statement_definitely_yields(statement) {
            return true;
        }
        if crate::check::narrowing::terminates(statement) {
            break;
        }
    }
    false
}

fn statement_definitely_yields(statement: &tsp_syntax::ast::Statement) -> bool {
    match &statement.kind {
        StmtKind::Expr { expr, .. } => matches!(expr.kind, ExprKind::Yield { .. }),
        StmtKind::Block(inner) => block_definitely_yields(inner),
        StmtKind::If(branch) => {
            statement_definitely_yields(&branch.then_branch)
                && branch
                    .else_branch
                    .as_deref()
                    .is_some_and(statement_definitely_yields)
        }
        _ => false,
    }
}

fn return_types_satisfy(types: &[TypeId], expected: TypeId) -> bool {
    !types.is_empty() && types.contains(&expected)
}

/// Either form of closure body accepted by the effect-row scanner.
pub(super) enum ClosureBody<'a> {
    Block(&'a tsp_syntax::ast::BlockStmt),
    Expr(&'a Expr),
}

struct ClosureEffectScanner<'c, 'a> {
    checker: &'c TypeChecker<'a>,
    module: ModuleId,
    handled: Vec<Vec<CapabilityKey>>,
    offered: HashSet<CapabilityKey>,
    throws: Vec<TypeId>,
    injects: Vec<CapabilityKey>,
}

impl ClosureEffectScanner<'_, '_> {
    fn suppressed(&self, key: &CapabilityKey) -> bool {
        if self.offered.contains(key) {
            return true;
        }
        self.handled.iter().any(|handled| {
            handled.iter().any(|candidate| {
                candidate == key
                    || (candidate.tag.is_none()
                        && key.tag.is_none()
                        && candidate.ty == key.ty
                        && (candidate.operation.is_none()
                            || key.operation.is_none()
                            || candidate.operation == key.operation))
            })
        })
    }

    fn add_effect(&mut self, key: CapabilityKey) {
        if !self.suppressed(&key) {
            self.injects.push(key);
        }
    }

    fn add_throws(&mut self, ty: TypeId) {
        if !matches!(ty, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            self.throws.push(ty);
        }
    }

    fn injected_binding(&mut self, statement: &Statement) {
        let Some(annotation) = statement.annotations.iter().find(|annotation| {
            matches!(
                self.checker
                    .result
                    .capability_annotations
                    .get(&annotation.span),
                Some(CapabilityAnnotation::InjectBinding { .. })
            )
        }) else {
            return;
        };
        let Some(CapabilityAnnotation::InjectBinding { tag }) = self
            .checker
            .result
            .capability_annotations
            .get(&annotation.span)
        else {
            return;
        };
        let tag = tag.clone();
        let StmtKind::Variable(variable) = &statement.kind else {
            return;
        };
        let BindingPattern::Ident { name, .. } = &variable.pattern else {
            return;
        };
        let Some(symbol) = self.checker.analysis.span_refs.get(&name.span).copied() else {
            return;
        };
        let ty = self
            .checker
            .result
            .binding_types
            .get(&symbol)
            .or_else(|| self.checker.world.value_types.get(&symbol))
            .copied();
        let Some(ty) = ty else {
            return;
        };
        let is_effect = matches!(
            self.checker.world.arena.get(ty),
            Type::Nominal { symbol, .. } if self.checker.world.registry.is_effect(*symbol)
        );
        if is_effect {
            // Operation calls on an effect handle are recorded at the call.
            return;
        }
        self.add_effect(CapabilityKey {
            ty,
            tag,
            operation: None,
        });
    }
}

impl<'a> Visitor<'a> for ClosureEffectScanner<'_, '_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        match &node.kind {
            StmtKind::Try(try_stmt) => {
                // Walk the `try` body with the caught operations suppressed.
                let mut handlers = Vec::new();
                for catch in &try_stmt.catches {
                    if let Some(CatchBinding::Effect(effect)) = &catch.binding {
                        if let Some(info) = self.checker.result.effect_catches.get(&effect.span) {
                            handlers.push(CapabilityKey::effect(info.effect_type, &info.operation));
                        }
                    }
                }
                self.handled.push(handlers);
                self.visit_block(&try_stmt.body);
                self.handled.pop();
                for catch in &try_stmt.catches {
                    if let Some(guard) = &catch.guard {
                        self.visit_expr(guard);
                    }
                    self.visit_block(&catch.body);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.visit_block(finally);
                }
                return;
            }
            StmtKind::Variable(_) => {
                for annotation in &node.annotations {
                    if let Some(CapabilityAnnotation::Provide { keys }) = self
                        .checker
                        .result
                        .capability_annotations
                        .get(&annotation.span)
                    {
                        self.offered.extend(keys.iter().cloned());
                    }
                }
                self.injected_binding(node);
            }
            StmtKind::Throw(ThrowStmt { value: expr, .. }) => {
                if let Some(ty) = self
                    .checker
                    .result
                    .expr_types
                    .get(&(self.module, expr.id))
                    .copied()
                {
                    self.add_throws(ty);
                }
            }
            _ => {}
        }
        walk_statement(self, node);
    }

    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } = &node.kind
        {
            if let Some(ty) = self
                .checker
                .result
                .call_throws
                .get(&(self.module, node.id))
                .copied()
            {
                self.add_throws(ty);
            }
            if let ExprKind::Member {
                object, property, ..
            } = &callee.kind
            {
                if let Some(receiver) = self
                    .checker
                    .result
                    .expr_types
                    .get(&(self.module, object.id))
                    .copied()
                {
                    if matches!(
                        self.checker.world.arena.get(receiver),
                        Type::Nominal { symbol, .. } if self.checker.world.registry.is_effect(*symbol)
                    ) {
                        self.add_effect(CapabilityKey::effect(receiver, &property.name));
                    }
                }
            }
            if let Some(callee_ty) = self
                .checker
                .result
                .call_callee_types
                .get(&(self.module, node.id))
                .copied()
            {
                for key in crate::effects::callable_injects_in(
                    &self.checker.world.arena,
                    &self.checker.world.registry,
                    callee_ty,
                    None,
                ) {
                    self.add_effect(key);
                }
            }
            for argument in args {
                self.visit_expr(&argument.expr);
            }
            if let Some(block) = trailing_closure {
                self.visit_block(block);
            }
            return;
        }
        walk_expr(self, node);
    }
}
