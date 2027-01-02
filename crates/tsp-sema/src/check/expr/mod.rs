//! Bidirectional expression checking.
//!
//! Expressions are checked in one pass that synthesizes a type and validates
//! an optional contextual expectation. The responsibilities are split into:
//! - `literals`: literals, identifiers, `this`, and `super`;
//! - `control`: arrays, templates, conditionals, casts, async/yield, `match`,
//!   and `quote` expressions;
//! - `members`: member, namespace, and index access;
//! - `lvalue`: assignment, update, and lvalue checks;
//! - `closures`: arrow functions, generators, and callable-type helpers.

mod closures;
mod control;
mod literals;
mod lvalue;
mod members;

pub(crate) use literals::const_int_of_expr;

use tsp_syntax::ast::{BinaryOp, Expr, ExprKind, UnaryOp};

use super::TypeChecker;
use crate::ty::arena::{Type, TypeId};

impl<'a> TypeChecker<'a> {
    /// Synthesizes the type of `expr` with no contextual expectation.
    pub(crate) fn synth_expr(&mut self, expr: &Expr) -> TypeId {
        self.check_expr(expr, None)
    }

    /// Checks `expr` and optionally validates its type against `expected`.
    pub(crate) fn check_expr(&mut self, expr: &Expr, expected: Option<TypeId>) -> TypeId {
        self.result
            .overload_projections
            .remove(&(self.module, expr.id));
        let ty = self.check_expr_kind(expr, expected);
        let ty = self.contextual_overload_value(expr, ty, expected);
        self.record_expr(expr, ty);
        self.validate_expected(expr, ty, expected);
        ty
    }

    /// Checks a call argument in a parameter-polymorphic `@Forward` slot.
    /// Capability requirements may exceed the parameter's declared callable
    /// type because the callee forwards them to its caller.
    pub(crate) fn check_expr_allowing_capabilities(
        &mut self,
        expr: &Expr,
        expected: Option<TypeId>,
    ) -> TypeId {
        self.result
            .overload_projections
            .remove(&(self.module, expr.id));
        let ty = self.check_expr_kind(expr, expected);
        let ty = self.contextual_overload_value(expr, ty, expected);
        self.record_expr(expr, ty);
        if let Some(expected) = expected {
            if !matches!(ty, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                && !matches!(expected, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                && !self.is_assignable_allowing_capabilities(ty, expected)
            {
                let found = self.display(ty);
                let wanted = self.display(expected);
                self.error(
                    "E3055",
                    format!("type mismatch: expected `{wanted}`, found `{found}`"),
                    expr.span,
                );
            }
        }
        ty
    }

    /// Checks an expression in the `return` position of an `async` function.
    ///
    /// Contextual typing still uses the unwrapped fulfillment type, so an
    /// empty array literal (`return [];`) adopts the declared element type.
    /// A `return Promise<T, E>` expression is accepted by validating its
    /// fulfillment type `T` against the declared return type instead.
    pub(crate) fn check_async_return_expr(&mut self, expr: &Expr, expected: TypeId) -> TypeId {
        let ty = self.check_expr_kind(expr, Some(expected));
        let ty = self.contextual_overload_value(expr, ty, Some(expected));
        self.record_expr(expr, ty);
        if self.is_promise_type(ty) {
            let inner = self.unwrap_promise(ty);
            self.validate_expected(expr, inner, Some(expected));
        } else {
            self.validate_expected(expr, ty, Some(expected));
        }
        ty
    }

    /// Reports an error when a synthesized type does not satisfy an explicit
    /// contextual expectation. Error and unknown types never cascade.
    pub(super) fn validate_expected(&mut self, expr: &Expr, ty: TypeId, expected: Option<TypeId>) {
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

    pub(super) fn check_expr_kind(&mut self, expr: &Expr, expected: Option<TypeId>) -> TypeId {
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
            ExprKind::Binary {
                op: op @ (BinaryOp::LogicalAnd | BinaryOp::LogicalOr),
                left,
                right,
            } => {
                self.check_short_circuit(*op, left, right);
                self.boolean_type()
            }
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
                effect_args,
                args,
                trailing_closure,
            } => self.check_call(super::calls::CallSite {
                expr,
                callee: callee.as_ref(),
                is_new: *is_new,
                is_optional: *is_optional,
                type_args: type_args.as_slice(),
                effect_args: effect_args.as_slice(),
                args: args.as_slice(),
                trailing_closure: trailing_closure.as_ref(),
                expected,
            }),
            ExprKind::ArrowFunction(arrow) => self.check_arrow_fn(arrow, expected),
            ExprKind::GeneratorFunction(generator) => self.check_generator_fn(generator),
            ExprKind::Match(match_expr) => self.check_match_expr(match_expr, expected),
            ExprKind::Try(try_expr) => self.check_try_expression(try_expr, expected),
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
    pub(super) fn check_import(&mut self, expr: &Expr, raw_source: &str) -> TypeId {
        let specifier = crate::module_graph::specifier_text(raw_source);
        let Some(target) = self
            .analysis
            .modules
            .resolve_specifier(self.module, raw_source)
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
}
