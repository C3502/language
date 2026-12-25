//! Bidirectional expression checking.
//!
//! [`TypeChecker::check_expr`] synthesizes a type for every expression and,
//! when a contextual `expected` type is supplied, validates that the result is
//! assignable to it. Literals adapt to explicit numeric contexts, member and
//! index access enforce visibility and mutability, and special forms such as
//! arrows, `match`, `await`, `quote`, and `as` / `instanceof` are handled here.

use std::collections::HashSet;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    AccessModifier, ArrayElement, ArrowBody, ArrowFnExpr, ArrowFnParams, AssignOp, BindingPattern,
    Expr, ExprKind, Ident, Literal, LiteralKind, MatchArmBody, NodeId, QuotePart, StmtKind,
    TemplatePart, UnaryOp, UpdateOp, VariableKind, YieldValue,
};

use super::{DeclRef, LocalBinding, ReturnContext, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{
    CallableParam, CallableType, LiteralTypeValue, TupleElementType, Type, TypeId,
};
use crate::ty::lower::{parse_float, parse_int, unescape_string};

/// The type and writability of an lvalue expression.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Lvalue {
    pub(crate) ty: TypeId,
    pub(crate) mutable: bool,
}

impl<'a> TypeChecker<'a> {
    /// Synthesizes the type of `expr` with no contextual expectation.
    pub(crate) fn synth_expr(&mut self, expr: &Expr) -> TypeId {
        self.check_expr(expr, None)
    }

    /// Checks `expr` and optionally validates its type against `expected`.
    pub(crate) fn check_expr(&mut self, expr: &Expr, expected: Option<TypeId>) -> TypeId {
        let ty = self.check_expr_kind(expr, expected);
        self.record_expr(expr, ty);
        self.validate_expected(expr, ty, expected);
        ty
    }

    /// Reports an error when a synthesized type does not satisfy an explicit
    /// contextual expectation. Error and unknown types never cascade.
    fn validate_expected(&mut self, expr: &Expr, ty: TypeId, expected: Option<TypeId>) {
        let Some(expected) = expected else {
            return;
        };
        if matches!(ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            || matches!(expected, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
        {
            return;
        }
        if self.is_assignable(ty, expected) {
            return;
        }
        let found = self.display(ty);
        let wanted = self.display(expected);
        self.error(
            "E3055",
            format!("type mismatch: expected `{wanted}`, found `{found}`"),
            expr.span,
        );
    }

    fn check_expr_kind(&mut self, expr: &Expr, expected: Option<TypeId>) -> TypeId {
        match &expr.kind {
            ExprKind::Literal(literal) => self.check_literal(literal, expected),
            ExprKind::Ident(ident) => self.check_ident(expr.id, ident, expected),
            ExprKind::This => self.check_this(expr.span),
            ExprKind::Super => self.check_super(expr.span),
            ExprKind::Paren(inner) => self.check_expr(inner, expected),
            ExprKind::Array(elements) => self.check_array(elements, expected),
            ExprKind::Template(template) => self.check_template(expr, template, expected),
            ExprKind::Unary { op, operand } => {
                // Literals adapt to a contextual float or fixed-width type.
                let adapted = expected.filter(|ty| self.is_explicit_numeric_context(*ty));
                if let Some(adapted) = adapted {
                    if matches!(operand.kind, ExprKind::Literal(_)) {
                        let operand_ty = self.check_expr(operand, Some(adapted));
                        if *op == UnaryOp::Minus && self.is_float_like(operand_ty) {
                            return operand_ty;
                        }
                        if *op == UnaryOp::Plus {
                            return operand_ty;
                        }
                    }
                }
                self.check_unary_op(expr, *op, operand)
            }
            ExprKind::Update { op, operand, .. } => self.check_update(expr, *op, operand),
            ExprKind::Binary { op, left, right } => {
                self.check_binary_op(expr, *op, left, right, expected)
            }
            ExprKind::Assign { op, left, right } => self.check_assign(expr, *op, left, right),
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => self.check_conditional(condition, then_branch, else_branch, expected),
            ExprKind::InstanceOf { expr: inner, ty } => {
                self.synth_expr(inner);
                let _ = self.lower_type(ty);
                self.boolean_type()
            }
            ExprKind::As { expr: inner, ty } => self.check_as(expr, inner, ty),
            ExprKind::Await(inner) => self.check_await(expr, inner),
            ExprKind::Yield { delegate, value } => self.check_yield(*delegate, value, expr.span),
            ExprKind::Member {
                object,
                property,
                optional,
            } => self.check_member(expr, object, property, *optional),
            ExprKind::Index {
                object,
                index,
                optional,
            } => self.check_index(expr, object, index, *optional),
            ExprKind::Call {
                callee,
                is_new,
                is_optional,
                type_args,
                args,
                trailing_closure,
            } => self.check_call(
                expr,
                callee,
                *is_new,
                *is_optional,
                type_args,
                args,
                trailing_closure.as_ref(),
                expected,
            ),
            ExprKind::ArrowFunction(arrow) => self.check_arrow_fn(arrow, expected),
            ExprKind::GeneratorFunction(generator) => self.check_generator_fn(generator),
            ExprKind::Match(match_expr) => self.check_match_expr(match_expr, expected),
            ExprKind::Import(source) => self.check_import(expr, source),
            ExprKind::Quote(quote) => self.check_quote(quote),
        }
    }

    /// Types a compile-time-determinable dynamic `import("./target")` as
    /// `Promise<typeof import("./target"), Error>`.
    ///
    /// The target module is already loaded by the module graph; the module
    /// namespace type is the nominal identity shared with `typeof import(...)`
    /// and `import * as ns`. Runtime loading of the module object is a backend
    /// concern, so IR lowering reports a hard diagnostic when it cannot lower
    /// the expression.
    fn check_import(&mut self, expr: &Expr, raw_source: &str) -> TypeId {
        let specifier = crate::module_graph::specifier_text(raw_source);
        let Some(target) = self
            .analysis
            .modules
            .resolve_specifier(self.module, specifier)
        else {
            return self.error(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                expr.span,
            );
        };
        let Some(namespace) = self.analysis.module_namespace(target) else {
            return self.error(
                "E2103",
                format!("module `{specifier}` has no namespace type"),
                expr.span,
            );
        };
        let Some(promise) = self.well_known().promise else {
            return self.error(
                "E2103",
                "cannot type dynamic `import(...)`: `std/async` does not export `Promise`",
                expr.span,
            );
        };
        let namespace_ty = self.arena_mut().intern(Type::Namespace(namespace));
        let error_ty = match self.well_known().error {
            Some(error) => self.arena_mut().nominal(error, Vec::new()),
            None => TypeId::ERROR,
        };
        self.arena_mut()
            .nominal(promise, vec![namespace_ty, error_ty])
    }

    // ------------------------------------------------------------------
    // Literals and names
    // ------------------------------------------------------------------

    fn check_literal(&mut self, literal: &Literal, expected: Option<TypeId>) -> TypeId {
        match &literal.kind {
            LiteralKind::Int(raw) => {
                let value = parse_int(false, raw).unwrap_or(0);
                if let Some(expected) = expected {
                    if let Type::Nominal { symbol, .. } = self.arena().get(expected).clone() {
                        if self.is_float_nominal(symbol) {
                            return expected;
                        }
                        if let Some((low, high)) = self.well_known().int_range(symbol) {
                            if value < low || value > high {
                                let name = self.display(expected);
                                self.error(
                                    "E3040",
                                    format!(
                                        "integer literal `{value}` is out of range for `{name}`"
                                    ),
                                    literal.span,
                                );
                                return TypeId::ERROR;
                            }
                            return expected;
                        }
                    }
                }
                self.arena_mut()
                    .intern(Type::Literal(LiteralTypeValue::Int(value)))
            }
            LiteralKind::Float(raw) => {
                let value = parse_float(false, raw).unwrap_or(0.0);
                if let Some(expected) = expected {
                    if let Type::Nominal { symbol, .. } = self.arena().get(expected).clone() {
                        if self.is_float_nominal(symbol) {
                            return expected;
                        }
                    }
                }
                self.arena_mut()
                    .intern(Type::Literal(LiteralTypeValue::float(value)))
            }
            LiteralKind::String(raw) => {
                let value = unescape_string(raw);
                self.arena_mut()
                    .intern(Type::Literal(LiteralTypeValue::String(value)))
            }
            LiteralKind::Boolean(value) => self
                .arena_mut()
                .intern(Type::Literal(LiteralTypeValue::Bool(*value))),
            LiteralKind::RegExp { .. } => self.nominal_primitive(self.well_known().regexp),
            LiteralKind::Null => TypeId::NULL,
            LiteralKind::Undefined => TypeId::UNDEFINED,
        }
    }

    fn is_explicit_numeric_context(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Nominal { symbol, .. } => {
                self.is_integer_nominal(*symbol) || self.is_float_nominal(*symbol)
            }
            _ => false,
        }
    }

    /// Resolves the symbol denoted by an identifier expression.
    pub(crate) fn resolve_ident_symbol(&self, expr_id: NodeId, ident: &Ident) -> Option<SymbolId> {
        if let Some(symbol) = self.analysis.value_refs.get(&(self.module, expr_id)) {
            return Some(*symbol);
        }
        if let Some(binding) = self.lookup_local(&ident.name) {
            if binding.symbol.is_some() {
                return binding.symbol;
            }
        }
        self.analysis
            .symbols
            .lookup_value(self.module_scope, &ident.name)
    }

    /// Resolves the symbol denoted by an identifier expression when its AST
    /// node id is not known (for example an arrow parameter name).
    pub(crate) fn resolve_ident_name_symbol(&self, ident: &Ident) -> Option<SymbolId> {
        if let Some(symbol) = self.symbol_at(ident.span) {
            return Some(symbol);
        }
        if let Some(binding) = self.lookup_local(&ident.name) {
            if binding.symbol.is_some() {
                return binding.symbol;
            }
        }
        self.analysis
            .symbols
            .lookup_value(self.module_scope, &ident.name)
    }

    pub(crate) fn local_by_symbol(&self, symbol: SymbolId) -> Option<LocalBinding> {
        self.locals
            .iter()
            .rev()
            .flat_map(|frame| frame.values())
            .find(|binding| binding.symbol == Some(symbol))
            .cloned()
    }

    fn check_ident(&mut self, node: NodeId, ident: &Ident, expected: Option<TypeId>) -> TypeId {
        let symbol = self.resolve_ident_symbol(node, ident);
        if let Some(symbol) = symbol {
            if let Some(binding) = self.local_by_symbol(symbol) {
                return binding.ty;
            }
        }
        if let Some(binding) = self.lookup_local(&ident.name) {
            return binding.ty;
        }
        let Some(symbol) = symbol else {
            return TypeId::UNKNOWN;
        };
        let ty = self.symbol_value_type(symbol);
        if ty != TypeId::UNKNOWN {
            return ty;
        }
        if let Some(expected) = expected {
            if self.is_numeric_like(expected) {
                return TypeId::UNKNOWN;
            }
        }
        TypeId::UNKNOWN
    }

    /// Computes the value type of a named declaration when used as an
    /// expression (class constructor, function value, enum namespace, etc.).
    pub(crate) fn symbol_value_type(&mut self, symbol: SymbolId) -> TypeId {
        let info = self.analysis.symbols.symbol(symbol).clone();
        match info.kind {
            SymbolKind::Class => self.arena_mut().intern(Type::ConstructorOf(symbol)),
            SymbolKind::Enum => self.arena_mut().intern(Type::Namespace(symbol)),
            SymbolKind::Namespace => {
                let namespace = self.analysis.canonical_namespace(symbol);
                self.arena_mut().intern(Type::Namespace(namespace))
            }
            SymbolKind::Function => self.function_value_type(symbol),
            SymbolKind::Variable(_) | SymbolKind::Parameter => self
                .result
                .binding_types
                .get(&symbol)
                .copied()
                .unwrap_or(TypeId::UNKNOWN),
            SymbolKind::EnumMember => {
                // Member expressions resolve `Color.Red` through the parent
                // enum path; a bare reference falls back to unknown.
                TypeId::UNKNOWN
            }
            _ => TypeId::UNKNOWN,
        }
    }

    pub(crate) fn function_value_type(&mut self, symbol: SymbolId) -> TypeId {
        let info = self.analysis.symbols.symbol(symbol).clone();
        let Some(node) = info.overloads.first().copied() else {
            return TypeId::UNKNOWN;
        };
        let Some(DeclRef::Function(function)) = self.decls.get(&(info.module, node)).copied()
        else {
            return TypeId::UNKNOWN;
        };
        let function = function.clone();
        let base_scope = self.symbol_binding_scope(symbol);
        let scope = self.type_scope_for_params(&function.type_params, base_scope);
        let env = crate::ty::TypeEnv::new(scope);
        let type_params: Vec<SymbolId> = function
            .type_params
            .iter()
            .filter_map(|param| self.world.span_symbols.get(&param.name.span).copied())
            .collect();
        let params = function
            .params
            .iter()
            .map(|param| {
                let ty = param
                    .ty
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, &env))
                    .unwrap_or(TypeId::UNKNOWN);
                let ty = if param.is_rest {
                    ty
                } else if param.is_optional {
                    self.arena_mut().optional(ty)
                } else {
                    ty
                };
                CallableParam {
                    name: param_name(&param.pattern),
                    ty,
                    is_optional: param.is_optional || param.default.is_some(),
                    is_rest: param.is_rest,
                }
            })
            .collect();
        let mut return_type = function
            .return_type
            .as_ref()
            .map(|ty| self.lower_type_in(ty, &env))
            .unwrap_or(TypeId::UNKNOWN);
        if function.is_generator {
            return_type = self
                .generator_return_types
                .get(&(info.module, function.span))
                .copied()
                .or_else(|| {
                    function
                        .return_type
                        .as_ref()
                        .and_then(|_| self.generator_parts(return_type).map(|_| return_type))
                })
                .unwrap_or(return_type);
        } else if function.is_async && !self.is_promise_type(return_type) {
            return_type = self.wrap_promise(return_type);
        }
        self.arena_mut().intern(Type::Callable(CallableType {
            is_constructor: false,
            is_async: function.is_async,
            type_params,
            params,
            return_type,
        }))
    }

    fn check_this(&mut self, span: Span) -> TypeId {
        if let Some(context) = self.classes.last() {
            context.this_type
        } else {
            self.error(
                "E3050",
                "`this` is only available inside a class or interface member",
                span,
            )
        }
    }

    fn check_super(&mut self, span: Span) -> TypeId {
        if let Some(context) = self.classes.last() {
            if let Some(super_type) = context.super_type {
                return super_type;
            }
        }
        self.error(
            "E3051",
            "`super` is only available inside a derived class member",
            span,
        )
    }

    // ------------------------------------------------------------------
    // Arrays, templates, conditionals, casts, await
    // ------------------------------------------------------------------

    fn check_array(
        &mut self,
        elements: &[Option<ArrayElement>],
        expected: Option<TypeId>,
    ) -> TypeId {
        if let Some(expected) = expected {
            match self.arena().get(expected).clone() {
                Type::Tuple {
                    elements: expected_elements,
                    ..
                } => {
                    return self.check_array_as_tuple(elements, &expected_elements);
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

    fn check_array_as_tuple(
        &mut self,
        elements: &[Option<ArrayElement>],
        expected: &[TupleElementType],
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
            is_readonly: false,
            elements: tuple_elements,
        })
    }

    fn check_spread_against(&mut self, ty: TypeId, expected: Option<TypeId>, span: Span) {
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

    fn check_template(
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

    fn check_conditional(
        &mut self,
        condition: &Expr,
        then_branch: &Expr,
        else_branch: &Expr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let boolean = self.boolean_type();
        self.check_expr(condition, Some(boolean));
        let then_ty = self.check_expr(then_branch, expected);
        if let Some(expected) = expected {
            let else_ty = self.check_expr(else_branch, Some(expected));
            let _ = else_ty;
            return expected;
        }
        let else_ty = self.synth_expr(else_branch);
        let result = self.arena_mut().union(&[then_ty, else_ty]);
        self.widen_literal(result)
    }

    fn check_as(&mut self, expr: &Expr, inner: &Expr, ty: &tsp_syntax::ast::TypeNode) -> TypeId {
        let source = self.synth_expr(inner);
        let target = self.lower_type(ty);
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

    fn is_statically_castable(&self, source: TypeId, target: TypeId) -> bool {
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

    fn cast_members_related(&self, source: TypeId, target: TypeId) -> bool {
        match self.arena().get(source) {
            Type::Intersection(members) => members
                .iter()
                .any(|member| self.is_statically_castable(*member, target)),
            _ => false,
        }
    }

    fn check_await(&mut self, expr: &Expr, inner: &Expr) -> TypeId {
        if self.in_trailing_closure {
            self.error(
                "E3042",
                "`await` is not allowed directly inside a trailing closure",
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

    fn check_yield(&mut self, delegate: bool, value: &Option<YieldValue>, span: Span) -> TypeId {
        if self.match_arm_depth > 0 {
            if let Some(YieldValue::Expr(inner)) = value {
                self.synth_expr(inner);
            }
            return TypeId::UNKNOWN;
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

    // ------------------------------------------------------------------
    // Member and index access
    // ------------------------------------------------------------------

    fn check_member(
        &mut self,
        expr: &Expr,
        object: &Expr,
        property: &Ident,
        optional: bool,
    ) -> TypeId {
        // Namespace/class members such as `Int.Int8`, `Math.getPi`, and
        // `Color.Red` are resolved directly to a declaration symbol.
        if let Some(symbol) = self.resolve_namespace_member(expr, object, property) {
            if let Some(parent) = self.object_symbol_of_expr(object) {
                if self.analysis.symbols.symbol(parent).kind == SymbolKind::Enum {
                    return self.instance_nominal(parent, Vec::new());
                }
            }
            let ty = self.symbol_value_type(symbol);
            if ty != TypeId::UNKNOWN {
                return ty;
            }
        }
        let mut object_ty = self.synth_expr(object);
        if optional {
            let stripped = self.strip_nullish(object_ty);
            let nullable = stripped != object_ty;
            object_ty = stripped;
            if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                return object_ty;
            }
            let member_ty = self.member_type(object_ty, property, expr.span);
            return if nullable {
                self.arena_mut().optional(member_ty)
            } else {
                member_ty
            };
        }
        if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
            return object_ty;
        }
        if self.is_nullish_union(object_ty) {
            let display = self.display(object_ty);
            self.error(
                "E3043",
                format!(
                    "object of type `{display}` may be null or undefined; use optional chaining"
                ),
                object.span,
            );
            return TypeId::ERROR;
        }
        self.member_type(object_ty, property, expr.span)
    }

    pub(crate) fn resolve_namespace_member(
        &mut self,
        expr: &Expr,
        object: &Expr,
        property: &Ident,
    ) -> Option<SymbolId> {
        if let Some(symbol) = self.analysis.value_refs.get(&(self.module, expr.id)) {
            return Some(*symbol);
        }
        let parent = self.object_symbol_of_expr(object)?;
        let info = self.analysis.symbols.symbol(parent);
        info.namespace_scope?;
        self.analysis
            .symbols
            .lookup_member_in_namespace(parent, &property.name)
    }

    pub(crate) fn object_symbol_of_expr(&self, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Ident(ident) => self.resolve_ident_symbol(expr.id, ident),
            ExprKind::Member {
                object, property, ..
            } => self.resolve_namespace_member_name(object, property),
            ExprKind::Paren(inner) => self.object_symbol_of_expr(inner),
            _ => None,
        }
    }

    fn resolve_namespace_member_name(&self, object: &Expr, property: &Ident) -> Option<SymbolId> {
        let parent = self.object_symbol_of_expr(object)?;
        self.analysis
            .symbols
            .lookup_member_in_namespace(parent, &property.name)
    }

    fn member_type(&mut self, object_ty: TypeId, property: &Ident, span: Span) -> TypeId {
        let static_access = matches!(
            self.arena().get(object_ty),
            Type::ConstructorOf(_) | Type::Namespace(_)
        );
        if let Some(found) = self.lookup_member(object_ty, &property.name, static_access) {
            if !self.check_member_access(found.owner, found.sig.access, span) {
                return TypeId::ERROR;
            }
            return found.ty;
        }
        // Tuple and string-like structural members not modeled as nominals.
        if property.name == "length"
            && (matches!(self.arena().get(object_ty), Type::Tuple { .. })
                || self.is_string_like(object_ty))
        {
            return self.int_type();
        }
        if let Type::Tuple { elements, .. } = self.arena().get(object_ty).clone() {
            if let Some(rest) = elements.iter().find(|element| element.is_rest) {
                let inner = self
                    .arena()
                    .array_element(rest.ty)
                    .unwrap_or(TypeId::UNKNOWN);
                if let Some(member) = self.lookup_member(inner, &property.name, false) {
                    if !self.check_member_access(member.owner, member.sig.access, span) {
                        return TypeId::ERROR;
                    }
                    return member.ty;
                }
            }
        }
        let display = self.display(object_ty);
        self.error(
            "E3043",
            format!(
                "property `{}` does not exist on type `{display}`",
                property.name
            ),
            property.span,
        )
    }

    /// Reports visibility violations for a member owned by `owner`.
    pub(crate) fn check_member_access(
        &mut self,
        owner: SymbolId,
        access: AccessModifier,
        span: Span,
    ) -> bool {
        match access {
            AccessModifier::Public => true,
            AccessModifier::Private => {
                if self
                    .classes
                    .last()
                    .is_some_and(|context| context.symbol == owner)
                {
                    true
                } else {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`private` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    false
                }
            }
            AccessModifier::Protected => {
                let Some(current) = self.classes.last().map(|context| context.symbol) else {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`protected` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    return false;
                };
                if current == owner || self.class_is_subclass(current, owner) {
                    true
                } else {
                    let owner_name = self.analysis.symbols.symbol(owner).name.clone();
                    self.error(
                        "E3044",
                        format!("`protected` member of `{owner_name}` is not accessible here"),
                        span,
                    );
                    false
                }
            }
        }
    }

    /// Returns whether `sub` is a class that directly or transitively extends
    /// `base`.
    pub(crate) fn class_is_subclass(&self, sub: SymbolId, base: SymbolId) -> bool {
        let mut current = Some(sub);
        let mut seen = HashSet::new();
        while let Some(symbol) = current {
            if symbol == base {
                return true;
            }
            if !seen.insert(symbol) {
                return false;
            }
            current = self
                .world
                .registry
                .class(symbol)
                .and_then(|info| info.base_class)
                .and_then(|base_ty| match self.arena().get(base_ty) {
                    Type::Nominal { symbol, .. } => Some(*symbol),
                    _ => None,
                });
        }
        false
    }

    fn check_index(&mut self, expr: &Expr, object: &Expr, index: &Expr, optional: bool) -> TypeId {
        let mut object_ty = self.synth_expr(object);
        let mut nullable = false;
        if optional {
            let stripped = self.strip_nullish(object_ty);
            nullable = stripped != object_ty;
            object_ty = stripped;
        } else if self.is_nullish_union(object_ty) {
            let display = self.display(object_ty);
            self.error(
                "E3043",
                format!(
                    "object of type `{display}` may be null or undefined; use optional chaining"
                ),
                object.span,
            );
            return TypeId::ERROR;
        }
        if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
            self.synth_expr(index);
            return object_ty;
        }
        let result = self.index_read_type(expr, object_ty, index);
        if nullable {
            self.arena_mut().optional(result)
        } else {
            result
        }
    }

    fn index_read_type(&mut self, expr: &Expr, object_ty: TypeId, index: &Expr) -> TypeId {
        if let Some(element) = self.array_element_of(object_ty) {
            self.check_index_type(index);
            return element;
        }
        if self.is_string_like(object_ty) {
            self.check_index_type(index);
            return self.string_type();
        }
        match self.arena().get(object_ty).clone() {
            Type::Tuple { elements, .. } => {
                self.check_index_type(index);
                let constant = const_int_of_expr(index);
                if let Some(value) = constant {
                    return self.tuple_index_type(&elements, value, expr.span);
                }
                let mut members = Vec::new();
                for element in &elements {
                    if element.is_rest {
                        members.push(
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN),
                        );
                    } else {
                        members.push(element.ty);
                    }
                }
                if members.is_empty() {
                    TypeId::UNDEFINED
                } else {
                    self.arena_mut().union(&members)
                }
            }
            _ => {
                let index_ty = self.synth_expr(index);
                let Some(protocol) = self.protocols.get("IndexReadable") else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!("type `{display}` is not indexable"),
                        expr.span,
                    );
                    return TypeId::ERROR;
                };
                let Some(args) = self.find_protocol_implementation(object_ty, protocol) else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!("type `{display}` does not implement `IndexReadable`"),
                        expr.span,
                    );
                    return TypeId::ERROR;
                };
                self.dispatch_protocol(expr, protocol, "get", object_ty, args, &[index_ty])
            }
        }
    }

    /// Checks that an array, string, or tuple index expression is an `Int`.
    fn check_index_type(&mut self, index: &Expr) -> TypeId {
        let int_ty = self.int_type();
        let index_ty = self.synth_expr(index);
        if index_ty != TypeId::ERROR
            && index_ty != TypeId::UNKNOWN
            && !self.is_assignable(index_ty, int_ty)
        {
            let found = self.display(index_ty);
            self.error(
                "E3043",
                format!("index must be `Int`, found `{found}`"),
                index.span,
            );
            return TypeId::ERROR;
        }
        index_ty
    }

    fn tuple_index_type(
        &mut self,
        elements: &[TupleElementType],
        value: i64,
        span: Span,
    ) -> TypeId {
        if value < 0 {
            self.error(
                "E3045",
                format!("tuple index `{value}` is out of bounds"),
                span,
            );
            return TypeId::ERROR;
        }
        let index = value as usize;
        let fixed = elements.iter().filter(|element| !element.is_rest).count();
        let rest = elements.iter().find(|element| element.is_rest);
        if index < elements.len() && !elements[index].is_rest {
            let ty = elements[index].ty;
            // Ensure the fixed element is within the declared fixed range.
            if index < fixed || rest.is_none() {
                return ty;
            }
        }
        if index < fixed {
            return elements[index].ty;
        }
        if let Some(rest) = rest {
            return self.arena().array_element(rest.ty).unwrap_or(rest.ty);
        }
        self.error(
            "E3045",
            format!("tuple index `{index}` is out of bounds for tuple of length `{fixed}`"),
            span,
        );
        TypeId::ERROR
    }

    // ------------------------------------------------------------------
    // Assignments, updates, and lvalues
    // ------------------------------------------------------------------

    fn check_update(&mut self, expr: &Expr, op: UpdateOp, operand: &Expr) -> TypeId {
        let lvalue = self.check_lvalue(operand);
        if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
            let display = self.display(lvalue.ty);
            self.error(
                "E3046",
                format!("cannot update immutable value of type `{display}`"),
                operand.span,
            );
        }
        self.check_update_op(expr, op, lvalue.ty)
    }

    fn check_assign(&mut self, expr: &Expr, op: AssignOp, left: &Expr, right: &Expr) -> TypeId {
        let lvalue = self.check_lvalue(left);
        if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
            let display = self.display(lvalue.ty);
            self.error(
                "E3046",
                format!("cannot assign to immutable value of type `{display}`"),
                left.span,
            );
        }
        if op == AssignOp::Assign {
            self.check_expr(right, Some(lvalue.ty));
            return lvalue.ty;
        }
        if lvalue.ty == TypeId::ERROR {
            self.synth_expr(right);
            return TypeId::ERROR;
        }
        self.check_compound_assign(expr, op, lvalue.ty, right)
    }

    /// Checks an assignment target and returns its type and writability.
    pub(crate) fn check_lvalue(&mut self, expr: &Expr) -> Lvalue {
        match &expr.kind {
            ExprKind::Paren(inner) => self.check_lvalue(inner),
            ExprKind::Ident(ident) => {
                let symbol = self.resolve_ident_symbol(expr.id, ident);
                if let Some(symbol) = symbol {
                    if let Some(binding) = self.local_by_symbol(symbol) {
                        self.record_expr(expr, binding.ty);
                        return Lvalue {
                            ty: binding.ty,
                            mutable: binding.mutable,
                        };
                    }
                }
                if let Some(binding) = self.lookup_local(&ident.name) {
                    self.record_expr(expr, binding.ty);
                    return Lvalue {
                        ty: binding.ty,
                        mutable: binding.mutable,
                    };
                }
                let Some(symbol) = symbol else {
                    self.record_expr(expr, TypeId::UNKNOWN);
                    return Lvalue {
                        ty: TypeId::UNKNOWN,
                        mutable: false,
                    };
                };
                let ty = self.symbol_value_type(symbol);
                let mutable = matches!(
                    self.analysis.symbols.symbol(symbol).kind,
                    SymbolKind::Variable(VariableKind::Let) | SymbolKind::Parameter
                );
                self.record_expr(expr, ty);
                if ty == TypeId::UNKNOWN && !mutable {
                    // A declaration-backed variable may still have a type.
                    let error_ty = self.error(
                        "E3046",
                        format!("`{}` is not assignable", ident.name),
                        expr.span,
                    );
                    return Lvalue {
                        ty: error_ty,
                        mutable: false,
                    };
                }
                Lvalue { ty, mutable }
            }
            ExprKind::Member {
                object,
                property,
                optional: _,
            } => {
                let object_ty = self.synth_expr(object);
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.record_expr(expr, object_ty);
                    return Lvalue {
                        ty: object_ty,
                        mutable: false,
                    };
                }
                let static_access = matches!(
                    self.arena().get(object_ty),
                    Type::ConstructorOf(_) | Type::Namespace(_)
                );
                let Some(found) = self.lookup_member(object_ty, &property.name, static_access)
                else {
                    let display = self.display(object_ty);
                    self.error(
                        "E3043",
                        format!(
                            "property `{}` does not exist on type `{display}`",
                            property.name
                        ),
                        property.span,
                    );
                    return Lvalue {
                        ty: TypeId::ERROR,
                        mutable: false,
                    };
                };
                let _ = self.check_member_access(found.owner, found.sig.access, property.span);
                let ty = found.ty;
                self.record_expr(expr, ty);
                Lvalue {
                    ty,
                    mutable: !found.sig.is_readonly,
                }
            }
            ExprKind::Index { object, index, .. } => {
                let object_ty = self.synth_expr(object);
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    self.synth_expr(index);
                    self.record_expr(expr, object_ty);
                    return Lvalue {
                        ty: object_ty,
                        mutable: false,
                    };
                }
                if let Some(element) = self.array_element_of(object_ty) {
                    let is_readonly = matches!(
                        self.arena().get(object_ty),
                        Type::Nominal { symbol, .. } if self.well_known().is_readonly_array(*symbol)
                    );
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    self.record_expr(expr, element);
                    return Lvalue {
                        ty: element,
                        mutable: !is_readonly,
                    };
                }
                if self.is_string_like(object_ty) {
                    let int_ty = self.int_type();
                    self.check_expr(index, Some(int_ty));
                    let string_ty = self.string_type();
                    self.record_expr(expr, string_ty);
                    return Lvalue {
                        ty: string_ty,
                        mutable: false,
                    };
                }
                match self.arena().get(object_ty).clone() {
                    Type::Tuple {
                        is_readonly,
                        elements,
                    } => {
                        let int_ty = self.int_type();
                        self.check_expr(index, Some(int_ty));
                        let ty = match const_int_of_expr(index) {
                            Some(value) => self.tuple_index_type(&elements, value, expr.span),
                            None => {
                                let mut members = Vec::new();
                                for element in &elements {
                                    if element.is_rest {
                                        members.push(
                                            self.arena()
                                                .array_element(element.ty)
                                                .unwrap_or(TypeId::UNKNOWN),
                                        );
                                    } else {
                                        members.push(element.ty);
                                    }
                                }
                                if members.is_empty() {
                                    TypeId::UNDEFINED
                                } else {
                                    self.arena_mut().union(&members)
                                }
                            }
                        };
                        self.record_expr(expr, ty);
                        Lvalue {
                            ty,
                            mutable: !is_readonly,
                        }
                    }
                    _ => {
                        let index_ty = self.synth_expr(index);
                        let Some(protocol) = self.protocols.get("IndexReadable") else {
                            self.error("E3043", "type is not indexable", expr.span);
                            return Lvalue {
                                ty: TypeId::ERROR,
                                mutable: false,
                            };
                        };
                        let Some(args) = self.find_protocol_implementation(object_ty, protocol)
                        else {
                            let display = self.display(object_ty);
                            self.error(
                                "E3043",
                                format!("type `{display}` does not implement `IndexReadable`"),
                                expr.span,
                            );
                            return Lvalue {
                                ty: TypeId::ERROR,
                                mutable: false,
                            };
                        };
                        let ty = self.dispatch_protocol(
                            expr,
                            protocol,
                            "get",
                            object_ty,
                            args,
                            &[index_ty],
                        );
                        let writable =
                            self.protocols.get("IndexWritable").is_some_and(|writable| {
                                self.find_protocol_implementation(object_ty, writable)
                                    .is_some()
                            });
                        Lvalue {
                            ty,
                            mutable: writable,
                        }
                    }
                }
            }
            _ => {
                let ty = self.synth_expr(expr);
                Lvalue { ty, mutable: false }
            }
        }
    }

    // ------------------------------------------------------------------
    // Arrow functions, generators, match, quote
    // ------------------------------------------------------------------

    fn check_arrow_fn(&mut self, arrow: &ArrowFnExpr, expected: Option<TypeId>) -> TypeId {
        let expected_callable = expected.and_then(|ty| self.callable_of_type(ty));
        let expected_signature = expected_callable.as_ref().map(|callable| {
            (
                callable.params.clone(),
                callable.return_type,
                callable.is_async,
            )
        });

        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;

        let outer_env = self.current_env().clone();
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

        let mut callable_params = Vec::new();
        for (index, param) in params.iter().enumerate() {
            let expected_param = expected_signature
                .as_ref()
                .and_then(|(params, _, _)| params.get(index))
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
                    let annotation = param.ty.as_ref().map(|ty| self.lower_type_in(ty, &env));
                    let base_ty = annotation
                        .or_else(|| expected_param.as_ref().map(|param| param.ty))
                        .unwrap_or(TypeId::UNKNOWN);
                    let declared = if param.is_rest {
                        base_ty
                    } else if param.is_optional {
                        self.arena_mut().optional(base_ty)
                    } else {
                        base_ty
                    };
                    if let Some(default) = &param.default {
                        self.check_expr(default, Some(base_ty));
                    }
                    self.bind_binding_pattern(&param.pattern, declared, true);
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
        let expected_return = expected_signature.as_ref().map(|(_, ret, _)| *ret);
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
                let result = self.check_expr(inner, body_expected);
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
                    inferred_returns: Vec::new(),
                    generator: None,
                });
                self.push_locals();
                let tail = self.check_block_with_tail(block, body_expected);
                self.pop_locals();
                let collected = {
                    let context = self.returns.pop().expect("return context");
                    context.inferred_returns
                };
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

        let callable = CallableType {
            is_constructor: false,
            is_async: arrow.is_async,
            type_params: type_param_symbols,
            params: callable_params,
            return_type: declared_return,
        };
        self.arena_mut().intern(Type::Callable(callable))
    }

    pub(crate) fn accepts_no_return(&self, ty: TypeId) -> bool {
        ty == TypeId::VOID
            || ty == TypeId::UNDEFINED
            || ty == TypeId::UNKNOWN
            || ty == TypeId::NEVER
            || ty == TypeId::ERROR
            || self.is_assignable(TypeId::UNDEFINED, ty)
    }

    fn check_generator_fn(&mut self, generator: &tsp_syntax::ast::GeneratorFnExpr) -> TypeId {
        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;
        let saved_classes = std::mem::take(&mut self.classes);
        let outer_env = self.current_env().clone();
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
        for param in &generator.params {
            let base_ty = param
                .ty
                .as_ref()
                .map(|ty| self.lower_type_in(ty, &env))
                .unwrap_or(TypeId::UNKNOWN);
            let declared = if param.is_optional {
                self.arena_mut().optional(base_ty)
            } else {
                base_ty
            };
            self.bind_binding_pattern(&param.pattern, declared, true);
            callable_params.push(CallableParam {
                name: param_name(&param.pattern),
                ty: declared,
                is_optional: param.is_optional || param.default.is_some(),
                is_rest: param.is_rest,
            });
        }
        let return_type = generator
            .return_type
            .as_ref()
            .map(|ty| self.lower_type_in(ty, &env))
            .unwrap_or(TypeId::UNKNOWN);
        self.returns.push(ReturnContext {
            body_return: return_type,
            is_constructor: false,
            inferred_returns: Vec::new(),
            generator: None,
        });
        self.check_block(&generator.body);
        self.returns.pop();
        self.pop_locals();
        self.pop_env();
        self.classes = saved_classes;
        self.in_trailing_closure = saved_trailing;
        let type_params = generator
            .type_params
            .iter()
            .filter_map(|param| self.world.span_symbols.get(&param.name.span).copied())
            .collect();
        self.arena_mut().intern(Type::Callable(CallableType {
            is_constructor: false,
            is_async: generator.is_async,
            type_params,
            params: callable_params,
            return_type,
        }))
    }

    fn check_match_expr(
        &mut self,
        match_expr: &tsp_syntax::ast::MatchExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let scrutinee_ty = self.synth_expr(&match_expr.scrutinee);
        let mut results = Vec::new();
        for arm in &match_expr.arms {
            self.push_locals();
            self.bind_pattern(&arm.pattern, scrutinee_ty);
            if let Some(guard) = &arm.guard {
                let boolean = self.boolean_type();
                self.check_expr(guard, Some(boolean));
            }
            self.match_arm_depth += 1;
            let arm_ty = match &arm.body {
                MatchArmBody::Expr(expr) => self.check_expr(expr, expected),
                MatchArmBody::Block(block) => {
                    self.push_locals();
                    let tail = self.check_block_with_tail(block, expected);
                    self.pop_locals();
                    match tail {
                        Some(ty) => ty,
                        // A branch that delivers through `yield` has no normal
                        // fallthrough value, so it does not contribute `void`.
                        None if block_ends_with_match_yield(block) => TypeId::UNKNOWN,
                        None => TypeId::VOID,
                    }
                }
            };
            self.match_arm_depth -= 1;
            self.pop_locals();
            results.push(arm_ty);
        }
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

    fn check_quote(&mut self, quote: &tsp_syntax::ast::QuoteExpr) -> TypeId {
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

    // ------------------------------------------------------------------
    // Shared structural helpers
    // ------------------------------------------------------------------

    /// Returns whether `ty` is a nullable union (includes null or undefined).
    pub(crate) fn is_nullish_union(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Null | Type::Undefined => true,
            Type::Union(members) => members
                .iter()
                .any(|member| matches!(self.arena().get(*member), Type::Null | Type::Undefined)),
            _ => false,
        }
    }

    pub(crate) fn array_element_of(&self, ty: TypeId) -> Option<TypeId> {
        self.arena().array_element(ty)
    }

    fn spread_element_types(&mut self, ty: TypeId, span: Span) -> Vec<TypeId> {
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

fn param_name(pattern: &BindingPattern) -> String {
    match pattern {
        BindingPattern::Ident { name, .. } => name.name.clone(),
        BindingPattern::Array { .. } => String::new(),
    }
}

fn tuple_expected_at(elements: &[TupleElementType], position: usize) -> Option<TypeId> {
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

/// Extracts a constant integer from a literal, negation, or parenthesized
/// expression. Used for static tuple bounds checks.
pub(crate) fn const_int_of_expr(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Paren(inner) => const_int_of_expr(inner),
        ExprKind::Literal(literal) => match &literal.kind {
            LiteralKind::Int(raw) => parse_int(false, raw),
            _ => None,
        },
        ExprKind::Unary {
            op: UnaryOp::Minus,
            operand,
        } => match &operand.kind {
            ExprKind::Literal(literal) => match &literal.kind {
                LiteralKind::Int(raw) => parse_int(true, raw),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn statement_returns_block(block: &tsp_syntax::ast::BlockStmt) -> bool {
    super::stmt::block_returns(block)
}

/// Returns whether `block` ends with a `yield` statement delivering to the
/// enclosing match arm.
fn block_ends_with_match_yield(block: &tsp_syntax::ast::BlockStmt) -> bool {
    block
        .statements
        .last()
        .is_some_and(|statement| match &statement.kind {
            StmtKind::Expr { expr, .. } => matches!(expr.kind, ExprKind::Yield { .. }),
            StmtKind::Block(inner) => block_ends_with_match_yield(inner),
            _ => false,
        })
}

fn return_types_satisfy(types: &[TypeId], expected: TypeId) -> bool {
    !types.is_empty() && types.contains(&expected)
}
