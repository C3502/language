//! Arrays, templates, conditionals, casts, async/yield, `match`, and `quote`.

use super::closures::{block_definitely_yields, tuple_expected_at};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{ArrayElement, Expr, MatchArmBody, QuotePart, TemplatePart, YieldValue};

use super::super::TypeChecker;
use crate::ty::arena::{TupleElementType, Type, TypeId};

impl<'a> TypeChecker<'a> {
    pub(super) fn check_array(
        &mut self,
        elements: &[Option<ArrayElement>],
        expected: Option<TypeId>,
    ) -> TypeId {
        if let Some(expected) = expected {
            match self.arena().get(expected).clone() {
                Type::Tuple {
                    elements: expected_elements,
                    is_readonly,
                } => {
                    return self.check_array_as_tuple(elements, &expected_elements, is_readonly);
                }
                _ if self.array_element_of(expected).is_some() => {
                    let element_expected = self.array_element_of(expected);
                    for element in elements.iter().flatten() {
                        let ty = self.check_expr(&element.expr, element_expected);
                        if element.is_spread {
                            self.check_spread_against(ty, element_expected, element.span);
                        }
                    }
                    return expected;
                }
                _ => {}
            }
        }
        let mut element_types = Vec::new();
        for element in elements.iter() {
            match element {
                None => element_types.push(TypeId::UNDEFINED),
                Some(element) => {
                    let ty = self.synth_expr(&element.expr);
                    if element.is_spread {
                        element_types.extend(self.spread_element_types(ty, element.span));
                    } else {
                        element_types.push(self.widen_literal(ty));
                    }
                }
            }
        }
        let union = if element_types.is_empty() {
            TypeId::UNKNOWN
        } else {
            self.arena_mut().union(&element_types)
        };
        self.arena_mut().array(union, false)
    }

    pub(super) fn check_array_as_tuple(
        &mut self,
        elements: &[Option<ArrayElement>],
        expected: &[TupleElementType],
        is_readonly: bool,
    ) -> TypeId {
        let mut tuple_elements = Vec::new();
        let mut position = 0usize;
        for element in elements.iter() {
            let Some(element) = element else {
                tuple_elements.push(TupleElementType {
                    label: None,
                    ty: TypeId::UNDEFINED,
                    is_rest: false,
                });
                position += 1;
                continue;
            };
            let expected_ty = tuple_expected_at(expected, position);
            if element.is_spread {
                let ty = self.synth_expr(&element.expr);
                let spread = self.spread_element_types(ty, element.span);
                if let Some(inner) = self.array_element_of(ty) {
                    tuple_elements.push(TupleElementType {
                        label: None,
                        ty: self.arena_mut().array(inner, false),
                        is_rest: true,
                    });
                } else {
                    let widened: Vec<_> = spread
                        .into_iter()
                        .map(|ty| self.widen_literal(ty))
                        .collect();
                    for ty in widened {
                        tuple_elements.push(TupleElementType {
                            label: None,
                            ty,
                            is_rest: false,
                        });
                        position += 1;
                    }
                }
                continue;
            }
            let ty = self.check_expr(&element.expr, expected_ty);
            let ty = expected_ty
                .filter(|expected| *expected != TypeId::ERROR)
                .unwrap_or(ty);
            tuple_elements.push(TupleElementType {
                label: None,
                ty,
                is_rest: false,
            });
            position += 1;
        }
        self.arena_mut().intern(Type::Tuple {
            is_readonly,
            elements: tuple_elements,
        })
    }

    pub(super) fn check_spread_against(
        &mut self,
        ty: TypeId,
        expected: Option<TypeId>,
        span: Span,
    ) {
        if let Some(expected) = expected {
            if let Some(element) = self.array_element_of(ty) {
                if !self.is_assignable(element, expected) && element != TypeId::UNKNOWN {
                    let found = self.display(element);
                    let wanted = self.display(expected);
                    self.error(
                        "E3056",
                        format!("spread element `{found}` is not assignable to `{wanted}`"),
                        span,
                    );
                }
            }
        }
    }

    pub(super) fn check_template(
        &mut self,
        expr: &Expr,
        template: &tsp_syntax::ast::TemplateExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        if let Some(tag) = &template.tag {
            return self.check_tagged_template(expr, tag, template, expected);
        }
        for part in &template.parts {
            if let TemplatePart::Interpolation(interpolation) = part {
                self.synth_expr(&interpolation.expr);
            }
        }
        self.string_type()
    }

    pub(super) fn check_conditional(
        &mut self,
        condition: &Expr,
        then_branch: &Expr,
        else_branch: &Expr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let (then_facts, else_facts) = self.check_condition(condition);
        let before = self.narrowed_snapshot();
        let initialized = self.initialized_snapshot();
        self.apply_narrowed(&then_facts);
        let then_ty = self.check_expr(then_branch, expected);
        let then_state = self.narrowed_snapshot();
        let then_initialized = self.initialized_snapshot();
        self.restore_narrowed(&before);
        self.restore_initialized(&initialized);
        self.apply_narrowed(&else_facts);
        let else_ty = self.check_expr(else_branch, expected);
        self.narrowed_types = self.merge_alternatives(&then_state, &self.narrowed_snapshot());
        self.merge_initialized(&then_initialized, &self.initialized_snapshot());
        if let Some(expected) = expected {
            let _ = else_ty;
            return expected;
        }
        let result = self.arena_mut().union(&[then_ty, else_ty]);
        self.widen_literal(result)
    }

    pub(super) fn check_as(
        &mut self,
        expr: &Expr,
        inner: &Expr,
        ty: &tsp_syntax::ast::TypeNode,
    ) -> TypeId {
        let source = self.synth_expr(inner);
        let lowered_target = self.lower_type(ty);
        let this_type = self.classes.last().map(|context| context.this_type);
        let target = if let Some(this_type) = this_type {
            self.replace_this(lowered_target, this_type)
        } else if lowered_target != TypeId::THIS {
            // Preserve `this` default type arguments on nominal protocol casts
            // outside a class/interface body (e.g., `x as Equatable` where
            // `interface Equatable<T = this>`).
            self.replace_this(lowered_target, source)
        } else {
            lowered_target
        };
        if source == TypeId::ERROR || target == TypeId::ERROR {
            return target;
        }
        if !self.is_statically_castable(source, target) {
            let from = self.display(source);
            let to = self.display(target);
            self.error(
                "E3041",
                format!("type `{from}` cannot be statically cast to `{to}`"),
                expr.span,
            );
            return target;
        }
        target
    }

    pub(super) fn is_statically_castable(&self, source: TypeId, target: TypeId) -> bool {
        if source == target || source == TypeId::UNKNOWN || target == TypeId::UNKNOWN {
            return true;
        }
        if source == TypeId::ERROR || target == TypeId::ERROR || source == TypeId::NEVER {
            return true;
        }
        if self.is_assignable(source, target) || self.is_assignable(target, source) {
            return true;
        }
        // Any cast involving an open generic or `this` is deferred to runtime.
        match (self.arena().get(source), self.arena().get(target)) {
            (Type::TypeParam { .. }, _) | (_, Type::TypeParam { .. }) => true,
            (Type::Intersection(_), _) | (_, Type::Intersection(_)) => {
                self.cast_members_related(source, target)
            }
            _ => false,
        }
    }

    pub(super) fn cast_members_related(&self, source: TypeId, target: TypeId) -> bool {
        match self.arena().get(source) {
            Type::Intersection(members) => members
                .iter()
                .any(|member| self.is_statically_castable(*member, target)),
            _ => false,
        }
    }

    pub(super) fn check_await(&mut self, expr: &Expr, inner: &Expr) -> TypeId {
        self.try_await_stack.fill(true);
        if self.in_trailing_closure {
            self.error(
                "E3042",
                "`await` is not allowed directly inside a trailing closure",
                expr.span,
            );
        } else if !self.await_allowed() {
            self.error(
                "E3075",
                "`await` is only allowed in an async function or at module top level",
                expr.span,
            );
        }
        let inner_ty = self.synth_expr(inner);
        self.unwrap_promise(inner_ty)
    }

    /// Unwraps `Promise<T, E>` to `T`, distributing over unions.
    pub(crate) fn unwrap_promise(&mut self, ty: TypeId) -> TypeId {
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN {
            return ty;
        }
        match self.arena().get(ty).clone() {
            Type::Union(members) => {
                let unwrapped: Vec<_> = members
                    .into_iter()
                    .map(|member| self.unwrap_promise(member))
                    .collect();
                self.arena_mut().union(&unwrapped)
            }
            Type::Nominal { symbol, args } => {
                if self.well_known().is_promise(symbol) {
                    args.first().copied().unwrap_or(TypeId::UNKNOWN)
                } else {
                    ty
                }
            }
            _ => ty,
        }
    }

    pub(crate) fn is_promise_type(&self, ty: TypeId) -> bool {
        matches!(
            self.arena().get(ty),
            Type::Nominal { symbol, .. } if self.well_known().is_promise(*symbol)
        )
    }

    /// Wraps `T` into `Promise<T, never>` when the standard `Promise` exists.
    pub(crate) fn wrap_promise(&mut self, inner: TypeId) -> TypeId {
        match self.well_known().promise {
            Some(symbol) => {
                let error = TypeId::NEVER;
                self.arena_mut().nominal(symbol, vec![inner, error])
            }
            None => inner,
        }
    }

    pub(super) fn check_yield(
        &mut self,
        delegate: bool,
        value: &Option<YieldValue>,
        span: Span,
    ) -> TypeId {
        if let Some((expected, _)) = self.match_yields.last() {
            let expected = *expected;
            let ty = match value {
                Some(YieldValue::Expr(inner)) => self.check_expr(inner, expected),
                Some(YieldValue::Type(node)) => self.lower_type(node),
                None => TypeId::UNDEFINED,
            };
            if let Some((_, types)) = self.match_yields.last_mut() {
                types.push(ty);
            }
            return ty;
        }
        let Some((yield_type, infer_yield)) = self
            .returns
            .last()
            .and_then(|ctx| ctx.generator.as_ref())
            .map(|ctx| (ctx.yield_type, ctx.infer_yield))
        else {
            self.error(
                "E3065",
                "`yield` is only allowed inside a generator function",
                span,
            );
            return TypeId::ERROR;
        };
        let found = match value {
            Some(YieldValue::Expr(inner)) if delegate => {
                let iterable = self.synth_expr(inner);
                self.for_of_element_type(iterable, false, inner.span)
            }
            Some(YieldValue::Expr(inner)) => {
                if yield_type == TypeId::UNKNOWN {
                    let inferred = self.synth_expr(inner);
                    self.widen_literal(inferred)
                } else {
                    self.check_expr(inner, Some(yield_type))
                }
            }
            Some(YieldValue::Type(ty)) => self.lower_type(ty),
            None => TypeId::VOID,
        };
        if yield_type != TypeId::UNKNOWN
            && found != TypeId::UNKNOWN
            && found != TypeId::ERROR
            && !self.is_assignable(found, yield_type)
        {
            self.error(
                "E3055",
                format!(
                    "yield value of type `{}` is not assignable to `{}`",
                    self.display(found),
                    self.display(yield_type)
                ),
                span,
            );
        } else if infer_yield && found != TypeId::UNKNOWN && found != TypeId::ERROR {
            if let Some(context) = self
                .returns
                .last_mut()
                .and_then(|ctx| ctx.generator.as_mut())
            {
                context.inferred_yields.push(found);
            }
        }
        TypeId::UNKNOWN
    }

    pub(super) fn check_match_expr(
        &mut self,
        match_expr: &tsp_syntax::ast::MatchExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let scrutinee_ty = self.synth_expr(&match_expr.scrutinee);
        let scrutinee_symbol = self.narrowable_symbol(&match_expr.scrutinee);
        let mut remaining = scrutinee_ty;
        let mut results = Vec::new();
        let initial = self.initialized_snapshot();
        let entry = self.narrowed_snapshot();
        let mut exit_writes = std::mem::take(&mut self.narrowing_mutations);
        let mut arm_writes = std::collections::HashSet::new();
        let mut guard_writes = std::collections::HashSet::new();
        let mut covered = Vec::new();
        for arm in &match_expr.arms {
            self.restore_initialized(&initial);
            self.restore_narrowed(&entry);
            // A failed guard can fall through to the next arm. A successful
            // arm's body cannot, so its mutations only affect the final join.
            self.narrowed_types
                .retain(|symbol, _| !guard_writes.contains(symbol));
            self.push_locals();
            self.bind_pattern(&arm.pattern, remaining);
            let matched = self
                .pattern_facts(&arm.pattern, remaining)
                .unwrap_or(remaining);
            if let Some(symbol) = scrutinee_symbol {
                if matched != TypeId::NEVER && !guard_writes.contains(&symbol) {
                    self.narrowed_types.insert(symbol, matched);
                }
            }
            if let Some(guard) = &arm.guard {
                let (yes, _) = self.check_condition(guard);
                self.apply_narrowed(&yes);
                guard_writes.extend(self.narrowing_mutations.iter().copied());
            }
            self.match_yields.push((expected, Vec::new()));
            let tail = match &arm.body {
                MatchArmBody::Expr(expr) => Some(self.check_expr(expr, expected)),
                MatchArmBody::Block(block) => self.check_block_with_tail(block, expected),
            };
            let (_, mut arm_results) = self.match_yields.pop().expect("active match arm");
            if let Some(ty) = tail {
                arm_results.push(ty);
            } else if let MatchArmBody::Block(block) = &arm.body {
                if !block_definitely_yields(block) {
                    arm_results.push(TypeId::VOID);
                }
            }
            self.pop_locals();
            arm_writes.extend(self.narrowing_mutations.drain());
            if arm.guard.is_none() {
                covered.push(&arm.pattern);
                remaining = self.subtract_patterns(remaining, &covered);
            }
            results.extend(arm_results);
        }
        self.restore_initialized(&initial);
        self.restore_narrowed(&entry);
        self.narrowed_types
            .retain(|symbol, _| !arm_writes.contains(symbol));
        exit_writes.extend(arm_writes);
        self.narrowing_mutations = exit_writes;
        if results.is_empty() {
            return TypeId::NEVER;
        }
        if let Some(expected) = expected {
            for result in &results {
                if *result != TypeId::ERROR
                    && *result != TypeId::UNKNOWN
                    && !self.is_assignable(*result, expected)
                {
                    let found = self.display(*result);
                    let wanted = self.display(expected);
                    self.error(
                        "E3055",
                        format!("type mismatch: expected `{wanted}`, found `{found}`"),
                        match_expr.span,
                    );
                }
            }
            return expected;
        }
        let result = self.arena_mut().union(&results);
        self.widen_literal(result)
    }

    pub(super) fn check_quote(&mut self, quote: &tsp_syntax::ast::QuoteExpr) -> TypeId {
        for part in &quote.parts {
            if let QuotePart::Interpolation(interpolation) = part {
                self.synth_expr(&interpolation.expr);
            }
        }
        match self.protocols.quote_expression {
            Some(symbol) => self.instance_nominal(symbol, Vec::new()),
            None => TypeId::UNKNOWN,
        }
    }
}
