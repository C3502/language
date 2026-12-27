//! Literal, identifier, `this`, and `super` expression typing.

use super::closures::param_name;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{Expr, ExprKind, Ident, Literal, LiteralKind, NodeId, UnaryOp};

use super::super::{DeclRef, LocalBinding, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{CallableParam, CallableType, LiteralTypeValue, Type, TypeId};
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
        let signatures: Vec<_> = info
            .overloads
            .iter()
            .filter_map(|&node| {
                let DeclRef::Function(function) = self.decls.get(&(info.module, node)).copied()?
                else {
                    return None;
                };
                Some(self.function_signature_type(symbol, info.module, function))
            })
            .collect();
        self.overload_value_type(signatures)
    }

    fn function_signature_type(
        &mut self,
        symbol: SymbolId,
        module: crate::ModuleId,
        function: &tsp_syntax::ast::FunctionDeclaration,
    ) -> TypeId {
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
                .get(&(module, function.span))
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
