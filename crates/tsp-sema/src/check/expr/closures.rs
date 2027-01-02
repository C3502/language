//! Arrow functions, generators, and callable-type helpers.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, BindingPattern, ExprKind, Ident, StmtKind,
};

use super::super::{GeneratorContext, LocalBinding, ReturnContext, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, CallableType, TupleElementType, Type, TypeId};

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

        let callable = CallableType {
            is_constructor: false,
            is_async: arrow.is_async,
            type_params: type_param_symbols,
            params: callable_params,
            return_type: declared_return,
            throws: TypeId::NEVER,
            injects: Vec::new(),
            throws_params: forward_indices.clone(),
            inject_params: forward_indices,
        };
        let ty = self.arena_mut().intern(Type::Callable(callable));
        self.result.closure_types.insert(arrow.span, ty);
        ty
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
        let params = callable
            .params
            .into_iter()
            .map(|mut param| {
                param.ty = self.substitute_type(param.ty, subst);
                param
            })
            .collect();
        let return_type = self.substitute_type(callable.return_type, subst);
        CallableType {
            params,
            return_type,
            ..callable
        }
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
