//! Literal, identifier, `this`, and `super` expression typing.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Expr, ExprKind, Ident, Literal, LiteralKind, NodeId, UnaryOp};

use super::super::{DeclRef, LocalBinding, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{LiteralTypeValue, Type, TypeId};
use crate::ty::lower::{parse_float, parse_int, unescape_string};

impl<'a> TypeChecker<'a> {
    pub(super) fn check_literal(&mut self, literal: &Literal, expected: Option<TypeId>) -> TypeId {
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

    pub(super) fn is_explicit_numeric_context(&self, ty: TypeId) -> bool {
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

    pub(super) fn check_ident(
        &mut self,
        node: NodeId,
        ident: &Ident,
        expected: Option<TypeId>,
    ) -> TypeId {
        let symbol = self.resolve_ident_symbol(node, ident);
        if let Some(symbol) = symbol {
            if let Some(binding) = self.local_by_symbol(symbol) {
                if !binding.initialized {
                    self.error(
                        "E3070",
                        format!("use of uninitialized local `{}`", ident.name),
                        ident.span,
                    );
                }
                return self
                    .narrowed_types
                    .get(&symbol)
                    .copied()
                    .unwrap_or(binding.ty);
            }
        }
        if let Some(binding) = self.lookup_local(&ident.name) {
            if !binding.initialized {
                self.error(
                    "E3070",
                    format!("use of uninitialized local `{}`", ident.name),
                    ident.span,
                );
            }
            return binding
                .symbol
                .and_then(|symbol| self.narrowed_types.get(&symbol).copied())
                .unwrap_or(binding.ty);
        }
        let Some(symbol) = symbol else {
            return TypeId::UNKNOWN;
        };
        self.check_macro_context_use(symbol, ident.span);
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
            SymbolKind::Variable(_) | SymbolKind::Parameter => {
                if let Some(ty) = self.result.binding_types.get(&symbol).copied() {
                    return ty;
                }
                // Declaration-file variables are never checked by a body walk.
                // Lower their annotation lazily the first time a consumer
                // reads the binding, then cache the result.
                let ty = self
                    .world
                    .lower_symbol_value_type(self.analysis, symbol)
                    .unwrap_or(TypeId::UNKNOWN);
                if ty != TypeId::UNKNOWN {
                    self.result.binding_types.insert(symbol, ty);
                }
                ty
            }
            SymbolKind::EnumMember => {
                let owner = {
                    let symbols = &self.analysis.symbols;
                    symbols.iter_symbols().find_map(|candidate| {
                        if candidate.kind != SymbolKind::Enum {
                            return None;
                        }
                        let scope = symbols.scope(candidate.namespace_scope?);
                        (scope.value_bindings.values().any(|id| *id == symbol))
                            .then_some(candidate.id)
                    })
                };
                owner
                    .map(|owner| self.enum_instance_type(owner))
                    .unwrap_or(TypeId::UNKNOWN)
            }
            _ => TypeId::UNKNOWN,
        }
    }

    pub(crate) fn function_value_type(&mut self, symbol: SymbolId) -> TypeId {
        let info = self.analysis.symbols.symbol(symbol);
        let previous = self.world.value_types.get(&symbol).copied();
        let mut lowerer = crate::ty::TypeLowerer::new(self.analysis, self.world);
        let mut signatures: Vec<TypeId> = info
            .overloads
            .iter()
            .filter_map(|&node| {
                let DeclRef::Function(function) = self.decls.get(&(info.module, node)).copied()?
                else {
                    return None;
                };
                Some(lowerer.lower_function_value_signature(symbol, function))
            })
            .collect();
        self.world.check_pending_bounds(self.analysis);
        // A fresh syntactic lowering only knows explicit annotations. Keep
        // effect parameters inferred from implementation bodies in earlier
        // passes when the checker re-materializes the function value type.
        if let Some(previous) = previous {
            for (index, signature) in signatures.iter_mut().enumerate() {
                let extra_inject = crate::effects::callable_inject_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    Some(index),
                );
                let extra_throws = crate::effects::callable_throws_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    Some(index),
                );
                if extra_inject.is_empty() && extra_throws.is_empty() {
                    continue;
                }
                if let Type::Callable(mut callable) = self.world.arena.get(*signature).clone() {
                    let changed_inject = crate::ty::arena::merge_param_indices(
                        &mut callable.inject_params,
                        extra_inject,
                    );
                    let changed_throws = crate::ty::arena::merge_param_indices(
                        &mut callable.throws_params,
                        extra_throws,
                    );
                    if changed_inject || changed_throws {
                        *signature = self.world.arena.intern(Type::Callable(callable));
                    }
                }
            }
        }
        self.overload_value_type(signatures)
    }

    pub(super) fn check_this(&mut self, span: Span) -> TypeId {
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

    pub(super) fn check_super(&mut self, span: Span) -> TypeId {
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
