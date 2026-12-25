//! Call resolution and overload checking for the TSP type checker.
//!
//! Inputs: a callee expression, optional explicit type arguments, positional
//! and spread arguments, an optional trailing closure, and a contextual
//! expected type. Outputs: the call's result type and, for the entry module, a
//! [`ResolvedCall`] entry consumed later by IR lowering.
//!
//! Responsibilities:
//! - resolve function, method, constructor, callable value, and `super` callees;
//! - build candidate signatures from declarations and nominal members;
//! - infer generic arguments, adapt numeric literals, and match optional and
//!   rest parameters;
//! - rank overloads, reject ambiguity, and check argument types
//!   bidirectionally;
//! - check trailing closures (with implicit return) and tagged templates.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    AccessModifier, Argument, BlockStmt, ClassDeclaration, ClassMember, Expr, ExprKind,
    FunctionDeclaration, Ident, InterfaceMember, LiteralKind, Parameter, TemplateExpr,
    TemplatePart, TypeNode, TypeParameter,
};

use super::stmt::block_returns;
use super::{DeclRef, LocalBinding, ResolvedCall, ReturnContext, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{CallableParam, CallableType, LiteralTypeValue, Type, TypeId};
use crate::ty::lower::TypeEnv;

/// How a selected call should be desugared later.
#[derive(Clone, Debug)]
enum CallKind {
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    Method {
        owner: SymbolId,
        name: String,
        overload_index: usize,
    },
    Constructor {
        class_symbol: SymbolId,
        overload_index: usize,
    },
    Callable,
}

impl CallKind {
    fn into_resolved(self) -> ResolvedCall {
        match self {
            CallKind::Function {
                symbol,
                overload_index,
            } => ResolvedCall::Function {
                symbol,
                overload_index,
            },
            CallKind::Method {
                owner,
                name,
                overload_index,
            } => ResolvedCall::Method {
                owner,
                name,
                overload_index,
            },
            CallKind::Constructor {
                class_symbol,
                overload_index,
            } => ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            },
            CallKind::Callable => ResolvedCall::CallableValue,
        }
    }
}

/// One parameter slot of a candidate signature.
#[derive(Clone, Copy, Debug)]
struct ParamSpec {
    ty: TypeId,
    is_optional: bool,
    is_rest: bool,
}

/// One candidate-level generic parameter with its lowered constraint/default.
#[derive(Clone, Debug)]
struct GenericSpec {
    symbol: Option<SymbolId>,
    constraint: Option<TypeId>,
    default: Option<TypeId>,
}

/// A callable overload ready for argument matching.
#[derive(Clone, Debug)]
struct Candidate {
    kind: CallKind,
    params: Vec<ParamSpec>,
    return_type: TypeId,
    is_constructor: bool,
    generics: Vec<GenericSpec>,
    declared_generics: usize,
}

/// Identifies the parameter slot that receives a particular argument.
#[derive(Copy, Clone, Debug)]
enum ParamRef {
    Fixed(usize),
    Rest(usize),
}

/// One prepared argument, after tuple-spread expansion.
#[derive(Clone, Debug)]
struct ArgInfo {
    ty: TypeId,
    is_spread: bool,
    is_trailing: bool,
    expr_index: Option<usize>,
    from_tuple_spread: bool,
}

/// Result of matching one candidate against the prepared arguments.
#[derive(Clone, Debug)]
struct MatchOutcome {
    subst: HashMap<SymbolId, TypeId>,
    omitted: usize,
    uses_rest: bool,
    adaptations: usize,
    arg_params: Vec<Option<ParamRef>>,
    trailing_param: Option<ParamRef>,
}

/// Why a candidate rejected the argument list.
#[derive(Copy, Clone, Debug)]
enum RejectReason {
    ExplicitArity,
    NoMatch,
}

/// Outcome of resolving the callee expression.
#[derive(Clone, Debug)]
enum CalleeLookup {
    Unknown,
    Rejected,
    NotCallable(TypeId),
    Candidates(Vec<Candidate>),
}

/// The full result of callee resolution.
#[derive(Clone, Debug)]
struct CalleeResolution {
    lookup: CalleeLookup,
    optional_result: bool,
    is_super: bool,
    label: String,
}

/// How constructor class type arguments are supplied.
enum ConstructorArgs {
    /// Infer class type parameters from the call arguments or explicit type
    /// arguments.
    Infer,
    /// Class type arguments are already known (for example from `super`).
    Known(Vec<TypeId>),
}

/// Constructor parameters in declaration or lowered-registry form.
enum ConstructorParams {
    Ast(Vec<Parameter>),
    Lowered(Vec<CallableParam>),
}

/// One constructor declaration before candidate construction.
struct ConstructorDecl {
    access: AccessModifier,
    params: ConstructorParams,
}

/// The AST pieces of one method overload used to build a candidate.
struct MethodDecl {
    is_async: bool,
    is_generator: bool,
    span: Span,
    type_params: Vec<TypeParameter>,
    params: Vec<Parameter>,
    return_type: Option<TypeNode>,
}

impl<'a> TypeChecker<'a> {
    /// Checks one call expression (`callee(...)`, `new C(...)`, `super(...)`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        is_new: bool,
        is_optional: bool,
        type_args: &[TypeNode],
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
        expected: Option<TypeId>,
    ) -> TypeId {
        let resolution = self.resolve_callee(callee, is_new);
        let infos = self.prepare_arguments(args, trailing_closure);
        let CalleeResolution {
            lookup,
            optional_result,
            is_super,
            label,
        } = resolution;
        let candidates = match lookup {
            CalleeLookup::Unknown => {
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::UNKNOWN;
            }
            CalleeLookup::Rejected => {
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::ERROR;
            }
            CalleeLookup::NotCallable(ty) => {
                self.report_not_callable(ty, is_new, expr.span);
                self.check_arguments_untyped(args, trailing_closure);
                return TypeId::ERROR;
            }
            CalleeLookup::Candidates(candidates) => candidates,
        };
        if candidates.is_empty() {
            self.report_not_callable(TypeId::UNKNOWN, is_new, expr.span);
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        }

        let explicit = self.lower_type_arguments(type_args);
        let Some((candidate, outcome)) =
            self.select_candidate(&candidates, &infos, &explicit, expected, expr.span, &label)
        else {
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        };

        if is_new && !candidate.is_constructor {
            self.error(
                "E3047",
                format!("`{label}` is not a constructor"),
                expr.span,
            );
            self.check_arguments_untyped(args, trailing_closure);
            return TypeId::ERROR;
        }

        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = outcome.subst.clone();

        let mut trailing_checked = false;
        if let (Some(block), Some(param_ref)) = (trailing_closure, outcome.trailing_param) {
            let raw = self.raw_param_type(&candidate, param_ref);
            let erased = self.erase_unbound_generics(raw, &generic_symbols, &subst);
            let expected_closure = self.usable_expected(erased);
            let closure_ty = self.check_closure_value(block, expected_closure);
            let mut trial = subst.clone();
            if self.unify_inner(raw, closure_ty, &generic_symbols, &mut trial, 0) {
                subst = trial;
            } else if self.contains_generic(raw, &generic_symbols) {
                let expected_ty = self.substitute_type(raw, &subst);
                let wanted = self.display(expected_ty);
                let found = self.display(closure_ty);
                self.error(
                    "E3055",
                    format!("type mismatch: expected `{wanted}`, found `{found}`"),
                    block.span,
                );
            }
            trailing_checked = true;
        }

        let mut checked = vec![false; args.len()];
        for (position, info) in infos.iter().enumerate() {
            if info.is_trailing {
                continue;
            }
            let Some(expr_index) = info.expr_index else {
                continue;
            };
            if checked[expr_index] {
                continue;
            }
            checked[expr_index] = true;
            let arg = &args[expr_index];
            if info.is_spread || info.from_tuple_spread {
                self.check_expr(&arg.expr, None);
                continue;
            }
            let param_ref = outcome.arg_params.get(position).copied().flatten();
            let raw = param_ref.map(|reference| self.raw_param_type(&candidate, reference));
            let expected_ty = raw.and_then(|raw| {
                self.argument_expected_type(
                    &candidate,
                    param_ref,
                    raw,
                    &generic_symbols,
                    &subst,
                    &arg.expr,
                )
            });
            let checked_ty = self.check_expr(&arg.expr, expected_ty);
            if let Some(raw) = raw {
                let mut trial = subst.clone();
                if self.unify_inner(raw, checked_ty, &generic_symbols, &mut trial, 0) {
                    subst = trial;
                } else if self.contains_generic(raw, &generic_symbols) {
                    let expected_ty = self.substitute_type(raw, &subst);
                    let wanted = self.display(expected_ty);
                    let found = self.display(checked_ty);
                    self.error(
                        "E3055",
                        format!("type mismatch: expected `{wanted}`, found `{found}`"),
                        arg.span,
                    );
                }
            }
        }
        for (index, arg) in args.iter().enumerate() {
            if !checked[index] {
                checked[index] = true;
                self.check_expr(&arg.expr, None);
            }
        }
        if let Some(block) = trailing_closure {
            if !trailing_checked {
                self.check_closure_value(block, None);
            }
        }

        self.complete_call(
            expr,
            &candidate,
            subst,
            optional_result,
            is_optional,
            is_super,
        )
    }

    /// Checks a tagged template expression such as `` tag`a ${x}` ``.
    pub(crate) fn check_tagged_template(
        &mut self,
        expr: &Expr,
        tag: &Expr,
        template: &TemplateExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let resolution = self.resolve_callee(tag, false);
        let CalleeResolution {
            lookup,
            is_super,
            label,
            ..
        } = resolution;

        let mut interpolations: Vec<&Expr> = Vec::new();
        let mut infos = vec![ArgInfo {
            ty: TypeId::UNKNOWN,
            is_spread: false,
            is_trailing: false,
            expr_index: None,
            from_tuple_spread: false,
        }];
        for part in &template.parts {
            let TemplatePart::Interpolation(interpolation) = part else {
                continue;
            };
            let index = interpolations.len();
            interpolations.push(&interpolation.expr);
            let ty = self.preview_type(&interpolation.expr);
            infos.push(ArgInfo {
                ty,
                is_spread: interpolation.is_spread,
                is_trailing: false,
                expr_index: Some(index),
                from_tuple_spread: false,
            });
        }

        let candidates = match lookup {
            CalleeLookup::Unknown => {
                self.check_expressions_untyped(&interpolations);
                return TypeId::UNKNOWN;
            }
            CalleeLookup::Rejected => {
                self.check_expressions_untyped(&interpolations);
                return TypeId::ERROR;
            }
            CalleeLookup::NotCallable(ty) => {
                self.report_not_callable(ty, false, tag.span);
                self.check_expressions_untyped(&interpolations);
                return TypeId::ERROR;
            }
            CalleeLookup::Candidates(candidates) => candidates,
        };
        if candidates.is_empty() {
            self.report_not_callable(TypeId::UNKNOWN, false, tag.span);
            self.check_expressions_untyped(&interpolations);
            return TypeId::ERROR;
        }

        let explicit = self.lower_type_arguments(&template.type_args);
        let Some((candidate, outcome)) =
            self.select_candidate(&candidates, &infos, &explicit, expected, expr.span, &label)
        else {
            self.check_expressions_untyped(&interpolations);
            return TypeId::ERROR;
        };

        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = outcome.subst.clone();
        let mut checked = vec![false; interpolations.len()];
        for (position, info) in infos.iter().enumerate().skip(1) {
            let Some(index) = info.expr_index else {
                continue;
            };
            if checked[index] {
                continue;
            }
            checked[index] = true;
            let interpolation = interpolations[index];
            if info.is_spread {
                self.check_expr(interpolation, None);
                continue;
            }
            let param_ref = outcome.arg_params.get(position).copied().flatten();
            let raw = param_ref.map(|reference| self.raw_param_type(&candidate, reference));
            let expected_ty = raw.and_then(|raw| {
                self.argument_expected_type(
                    &candidate,
                    param_ref,
                    raw,
                    &generic_symbols,
                    &subst,
                    interpolation,
                )
            });
            let checked_ty = self.check_expr(interpolation, expected_ty);
            if let Some(raw) = raw {
                let mut trial = subst.clone();
                if self.unify_inner(raw, checked_ty, &generic_symbols, &mut trial, 0) {
                    subst = trial;
                }
            }
        }
        for (index, interpolation) in interpolations.iter().enumerate() {
            if !checked[index] {
                self.check_expr(interpolation, None);
            }
        }

        self.complete_call(expr, &candidate, subst, false, false, is_super)
    }

    // ------------------------------------------------------------------
    // Callee resolution
    // ------------------------------------------------------------------

    fn resolve_callee(&mut self, callee: &Expr, is_new: bool) -> CalleeResolution {
        match &callee.kind {
            ExprKind::Paren(inner) => self.resolve_callee(inner, is_new),
            ExprKind::Ident(ident) => {
                let label = ident.name.clone();
                let lookup = self.resolve_ident_callee(callee, ident, is_new);
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super: false,
                    label,
                }
            }
            ExprKind::Super => {
                let lookup = self.resolve_super_constructor(callee.span);
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super: true,
                    label: "super".to_string(),
                }
            }
            ExprKind::Member {
                object,
                property,
                optional,
            } => self.resolve_member_callee(callee, object, property, *optional, is_new),
            _ => {
                let ty = self.synth_expr(callee);
                let lookup = self.candidates_from_value_type(ty, is_new, callee.span);
                let label = if ty == TypeId::UNKNOWN {
                    "expression".to_string()
                } else {
                    self.display(ty)
                };
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super: false,
                    label,
                }
            }
        }
    }

    fn resolve_ident_callee(&mut self, callee: &Expr, ident: &Ident, is_new: bool) -> CalleeLookup {
        if let Some(symbol) = self.resolve_ident_symbol(callee.id, ident) {
            if let Some(binding) = self.local_by_symbol(symbol) {
                return self.candidates_from_value_type(binding.ty, is_new, callee.span);
            }
            return self.callee_from_symbol(symbol, is_new, callee.span);
        }
        if let Some(binding) = self.lookup_local(&ident.name) {
            return self.candidates_from_value_type(binding.ty, is_new, callee.span);
        }
        CalleeLookup::Unknown
    }

    fn callee_from_symbol(&mut self, symbol: SymbolId, is_new: bool, span: Span) -> CalleeLookup {
        let info = self.analysis.symbols.symbol(symbol).clone();
        match info.kind {
            SymbolKind::Function => self.function_candidates(symbol),
            SymbolKind::Class => {
                self.constructor_candidates(symbol, ConstructorArgs::Infer, false, span)
            }
            SymbolKind::Interface => {
                let nominal = self.declared_nominal(symbol);
                self.candidates_from_value_type(nominal, is_new, span)
            }
            SymbolKind::Variable(_) | SymbolKind::Parameter => {
                if let Some(binding) = self.local_by_symbol(symbol) {
                    return self.candidates_from_value_type(binding.ty, is_new, span);
                }
                let ty = self.symbol_value_type(symbol);
                self.candidates_from_value_type(ty, is_new, span)
            }
            SymbolKind::Enum | SymbolKind::Namespace => {
                let ty = self.symbol_value_type(symbol);
                CalleeLookup::NotCallable(ty)
            }
            _ => CalleeLookup::Unknown,
        }
    }

    fn resolve_super_constructor(&mut self, span: Span) -> CalleeLookup {
        let Some(context) = self.classes.last().cloned() else {
            self.error(
                "E3051",
                "`super` is only available inside a derived class member",
                span,
            );
            return CalleeLookup::Rejected;
        };
        let Some(super_type) = context.super_type else {
            self.error(
                "E3051",
                "`super` is only available inside a derived class member",
                span,
            );
            return CalleeLookup::Rejected;
        };
        match self.arena().get(super_type).clone() {
            Type::Nominal { symbol, args } => {
                self.constructor_candidates(symbol, ConstructorArgs::Known(args), true, span)
            }
            Type::ConstructorOf(symbol) => {
                self.constructor_candidates(symbol, ConstructorArgs::Known(Vec::new()), true, span)
            }
            _ => CalleeLookup::Unknown,
        }
    }

    fn resolve_member_callee(
        &mut self,
        callee: &Expr,
        object: &Expr,
        property: &Ident,
        optional: bool,
        is_new: bool,
    ) -> CalleeResolution {
        let label = property.name.clone();
        let namespace_symbol = self.resolve_namespace_member(callee, object, property);
        if let Some(symbol) = namespace_symbol {
            if let Some(parent) = self.object_symbol_of_expr(object) {
                if self.world.registry.class(parent).is_some() {
                    if let Some(lookup) = self.static_member_callee(parent, property, is_new) {
                        return CalleeResolution {
                            lookup,
                            optional_result: false,
                            is_super: false,
                            label,
                        };
                    }
                }
                if let Some(enum_info) = self.world.registry.enumeration(parent).cloned() {
                    if enum_info.is_tagged {
                        if let Some(variant) =
                            enum_info.variants.iter().find(|v| v.name == property.name)
                        {
                            let generics: Vec<GenericSpec> = enum_info
                                .type_params
                                .iter()
                                .map(|tp| GenericSpec {
                                    symbol: Some(tp.symbol),
                                    constraint: tp.constraint,
                                    default: tp.default,
                                })
                                .collect();
                            let type_param_types: Vec<TypeId> = enum_info
                                .type_params
                                .iter()
                                .map(|tp| {
                                    self.arena_mut().intern(Type::TypeParam {
                                        symbol: tp.symbol,
                                        name: tp.name.clone(),
                                    })
                                })
                                .collect();
                            let return_type = self.arena_mut().nominal(parent, type_param_types);
                            let params: Vec<ParamSpec> = variant
                                .payload
                                .iter()
                                .map(|&ty| ParamSpec {
                                    ty,
                                    is_optional: false,
                                    is_rest: false,
                                })
                                .collect();
                            let candidate = Candidate {
                                kind: CallKind::Callable,
                                params,
                                return_type,
                                is_constructor: false,
                                declared_generics: generics.len(),
                                generics,
                            };
                            return CalleeResolution {
                                lookup: CalleeLookup::Candidates(vec![candidate]),
                                optional_result: false,
                                is_super: false,
                                label,
                            };
                        }
                    }
                }
                let lookup = self.callee_from_symbol(symbol, is_new, callee.span);
                if !matches!(lookup, CalleeLookup::Unknown) {
                    return CalleeResolution {
                        lookup,
                        optional_result: false,
                        is_super: false,
                        label,
                    };
                }
            }
        }

        let (receiver_ty, optional_result, is_super) = if matches!(object.kind, ExprKind::Super) {
            let Some(context) = self.classes.last().cloned() else {
                self.error(
                    "E3051",
                    "`super` is only available inside a derived class member",
                    object.span,
                );
                return CalleeResolution {
                    lookup: CalleeLookup::Rejected,
                    optional_result: false,
                    is_super: false,
                    label,
                };
            };
            let Some(super_type) = context.super_type else {
                self.error(
                    "E3051",
                    "`super` is only available inside a derived class member",
                    object.span,
                );
                return CalleeResolution {
                    lookup: CalleeLookup::Rejected,
                    optional_result: false,
                    is_super: false,
                    label,
                };
            };
            (super_type, false, true)
        } else {
            let mut object_ty = self.synth_expr(object);
            let mut nullable_result = false;
            if optional {
                let stripped = self.strip_nullish(object_ty);
                nullable_result = stripped != object_ty;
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
                return CalleeResolution {
                    lookup: CalleeLookup::Rejected,
                    optional_result: false,
                    is_super: false,
                    label,
                };
            }
            if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                return CalleeResolution {
                    lookup: CalleeLookup::Unknown,
                    optional_result: nullable_result,
                    is_super: false,
                    label,
                };
            }
            (object_ty, nullable_result, false)
        };

        let static_access = matches!(
            self.arena().get(receiver_ty),
            Type::ConstructorOf(_) | Type::Namespace(_)
        );
        let Some(found) = self.lookup_member(receiver_ty, &property.name, static_access) else {
            let display = self.display(receiver_ty);
            self.error(
                "E3043",
                format!(
                    "property `{}` does not exist on type `{display}`",
                    property.name
                ),
                property.span,
            );
            return CalleeResolution {
                lookup: CalleeLookup::Rejected,
                optional_result,
                is_super,
                label,
            };
        };
        if !self.check_member_access(found.owner, found.sig.access, property.span) {
            return CalleeResolution {
                lookup: CalleeLookup::Rejected,
                optional_result,
                is_super,
                label,
            };
        }
        let owner_args = self.owner_args_for_receiver(receiver_ty, found.owner);
        let candidates = self.collect_method_candidates(
            found.owner,
            owner_args,
            receiver_ty,
            &property.name,
            static_access,
        );
        if candidates.is_empty() {
            let lookup = self.candidates_from_value_type(found.ty, is_new, callee.span);
            return CalleeResolution {
                lookup,
                optional_result,
                is_super,
                label,
            };
        }
        self.record_expr(callee, found.ty);
        CalleeResolution {
            lookup: CalleeLookup::Candidates(candidates),
            optional_result,
            is_super,
            label,
        }
    }

    fn static_member_callee(
        &mut self,
        class_symbol: SymbolId,
        property: &Ident,
        is_new: bool,
    ) -> Option<CalleeLookup> {
        let static_receiver = self.arena_mut().intern(Type::ConstructorOf(class_symbol));
        let found = self.lookup_member(static_receiver, &property.name, true)?;
        if !self.check_member_access(found.owner, found.sig.access, property.span) {
            return Some(CalleeLookup::Rejected);
        }
        let owner_args = self.owner_args_for_receiver(static_receiver, found.owner);
        let candidates = self.collect_method_candidates(
            found.owner,
            owner_args,
            static_receiver,
            &property.name,
            true,
        );
        if candidates.is_empty() {
            return Some(self.candidates_from_value_type(found.ty, is_new, property.span));
        }
        Some(CalleeLookup::Candidates(candidates))
    }

    // ------------------------------------------------------------------
    // Candidate construction
    // ------------------------------------------------------------------

    fn candidates_from_value_type(&mut self, ty: TypeId, is_new: bool, span: Span) -> CalleeLookup {
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN {
            return CalleeLookup::Unknown;
        }
        match self.arena().get(ty).clone() {
            Type::Union(members) => {
                let mut combined = Vec::new();
                let mut saw_unknown = false;
                let mut saw_rejected = false;
                for member in members {
                    if matches!(self.arena().get(member), Type::Null | Type::Undefined) {
                        continue;
                    }
                    match self.candidates_from_value_type(member, is_new, span) {
                        CalleeLookup::Candidates(mut candidates) => {
                            combined.append(&mut candidates);
                        }
                        CalleeLookup::Unknown => saw_unknown = true,
                        CalleeLookup::Rejected => saw_rejected = true,
                        CalleeLookup::NotCallable(_) => {}
                    }
                }
                if !combined.is_empty() {
                    CalleeLookup::Candidates(combined)
                } else if saw_rejected {
                    CalleeLookup::Rejected
                } else if saw_unknown {
                    CalleeLookup::Unknown
                } else {
                    CalleeLookup::NotCallable(ty)
                }
            }
            Type::Intersection(members) => {
                let mut combined = Vec::new();
                for member in members {
                    if let CalleeLookup::Candidates(mut candidates) =
                        self.candidates_from_value_type(member, is_new, span)
                    {
                        combined.append(&mut candidates);
                    }
                }
                if combined.is_empty() {
                    CalleeLookup::NotCallable(ty)
                } else {
                    CalleeLookup::Candidates(combined)
                }
            }
            Type::Callable(callable) => {
                if is_new && !callable.is_constructor {
                    return CalleeLookup::NotCallable(ty);
                }
                let candidate = self.candidate_from_callable(callable, None);
                CalleeLookup::Candidates(vec![candidate])
            }
            Type::Nominal { symbol, args } => {
                if let Some(info) = self.world.registry.interface(symbol).cloned() {
                    let signatures = if is_new {
                        &info.construct_signatures
                    } else {
                        &info.call_signatures
                    };
                    if signatures.is_empty() {
                        return CalleeLookup::NotCallable(ty);
                    }
                    let subst = self.nominal_subst(symbol, &args);
                    let mut candidates = Vec::with_capacity(signatures.len());
                    for signature in signatures {
                        let substituted = self.substitute_callable(signature.clone(), &subst);
                        candidates.push(self.candidate_from_callable(substituted, Some(ty)));
                    }
                    return CalleeLookup::Candidates(candidates);
                }
                if is_new && self.world.registry.class(symbol).is_some() {
                    return self.constructor_candidates(
                        symbol,
                        ConstructorArgs::Known(args),
                        false,
                        span,
                    );
                }
                CalleeLookup::NotCallable(ty)
            }
            Type::ConstructorOf(symbol) => {
                self.constructor_candidates(symbol, ConstructorArgs::Infer, false, span)
            }
            Type::TypeParam { symbol, .. } => {
                if let Some(param) = self.find_type_param_decl(symbol) {
                    if let Some(constraint) = param.constraint {
                        let scope = self
                            .world
                            .type_param_scopes
                            .get(&symbol)
                            .copied()
                            .unwrap_or(self.module_scope);
                        let env = TypeEnv::new(scope);
                        let constraint_ty = self.lower_type_in(&constraint, &env);
                        return self.candidates_from_value_type(constraint_ty, is_new, span);
                    }
                }
                CalleeLookup::Unknown
            }
            _ => CalleeLookup::NotCallable(ty),
        }
    }

    fn candidate_from_callable(
        &mut self,
        callable: CallableType,
        receiver: Option<TypeId>,
    ) -> Candidate {
        let generic_symbols = callable.type_params.clone();
        let generics = self.generic_specs_from_symbols(&generic_symbols);
        let declared_generics = generic_symbols.len();
        let mut params = Vec::with_capacity(callable.params.len());
        for param in &callable.params {
            let ty = match receiver {
                Some(receiver) => self.replace_this(param.ty, receiver),
                None => param.ty,
            };
            params.push(ParamSpec {
                ty,
                is_optional: param.is_optional && !param.is_rest,
                is_rest: param.is_rest,
            });
        }
        let mut return_type = match receiver {
            Some(receiver) => self.replace_this(callable.return_type, receiver),
            None => callable.return_type,
        };
        if callable.is_async && !self.is_promise_type(return_type) {
            return_type = self.wrap_promise(return_type);
        }
        Candidate {
            kind: CallKind::Callable,
            params,
            return_type,
            is_constructor: callable.is_constructor,
            generics,
            declared_generics,
        }
    }

    fn function_candidates(&mut self, symbol: SymbolId) -> CalleeLookup {
        let info = self.analysis.symbols.symbol(symbol).clone();
        let base_scope = self.symbol_binding_scope(symbol);
        let mut candidates = Vec::new();
        for (overload_index, node) in info.overloads.iter().enumerate() {
            let Some(DeclRef::Function(function)) = self.decls.get(&(info.module, *node)).copied()
            else {
                continue;
            };
            let function: FunctionDeclaration = function.clone();
            let scope = self.type_scope_for_params(&function.type_params, base_scope);
            let env = TypeEnv::new(scope);
            let params = self.parameter_specs(&function.params, &env, None);
            let return_type = self.lower_return_type(
                function.return_type.as_ref(),
                function.is_async,
                &env,
                None,
            );
            let return_type = if function.is_generator {
                self.generator_return_types
                    .get(&(info.module, function.span))
                    .copied()
                    .unwrap_or(return_type)
            } else {
                return_type
            };
            let generics = self.lower_generics(&function.type_params, &env);
            candidates.push(Candidate {
                kind: CallKind::Function {
                    symbol,
                    overload_index,
                },
                params,
                return_type,
                is_constructor: false,
                generics,
                declared_generics: function.type_params.len(),
            });
        }
        if candidates.is_empty() {
            CalleeLookup::Unknown
        } else {
            CalleeLookup::Candidates(candidates)
        }
    }

    fn constructor_candidates(
        &mut self,
        symbol: SymbolId,
        bindings: ConstructorArgs,
        for_super: bool,
        span: Span,
    ) -> CalleeLookup {
        let Some(info) = self.world.registry.class(symbol).cloned() else {
            return CalleeLookup::Unknown;
        };
        if info.is_abstract && !for_super {
            let name = self.analysis.symbols.symbol(symbol).name.clone();
            self.error(
                "E3049",
                format!("cannot instantiate abstract class `{name}`"),
                span,
            );
            return CalleeLookup::Rejected;
        }

        let declarations = self.constructor_declarations(symbol, &info);
        let accessible: Vec<(usize, &ConstructorDecl)> = declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| self.constructor_is_accessible(symbol, declaration.access))
            .collect();
        if accessible.is_empty() {
            let name = self.analysis.symbols.symbol(symbol).name.clone();
            self.error(
                "E3048",
                format!("constructor of `{name}` is not accessible"),
                span,
            );
            return CalleeLookup::Rejected;
        }

        let class_scope = self.symbol_type_scope(symbol);
        let mut class_args = Vec::new();
        let mut class_subst = HashMap::new();
        let mut generics = Vec::new();
        let mut declared_generics = 0usize;
        match &bindings {
            ConstructorArgs::Known(known_args) => {
                class_args.extend(known_args.iter().copied());
                for (position, param) in info.type_params.iter().enumerate() {
                    if position < class_args.len() {
                        continue;
                    }
                    let argument = match param.default {
                        Some(default) => self.substitute_type(default, &class_subst),
                        None => self.arena_mut().intern(Type::TypeParam {
                            symbol: param.symbol,
                            name: param.name.clone(),
                        }),
                    };
                    class_args.push(argument);
                }
                for (param, argument) in info.type_params.iter().zip(class_args.iter()) {
                    class_subst.insert(param.symbol, *argument);
                }
            }
            ConstructorArgs::Infer => {
                for param in &info.type_params {
                    let argument = self.arena_mut().intern(Type::TypeParam {
                        symbol: param.symbol,
                        name: param.name.clone(),
                    });
                    class_subst.insert(param.symbol, argument);
                    class_args.push(argument);
                    generics.push(GenericSpec {
                        symbol: Some(param.symbol),
                        constraint: param.constraint,
                        default: param.default,
                    });
                }
                declared_generics = info.type_params.len();
            }
        }
        let instance = self.arena_mut().nominal(symbol, class_args);
        let return_type = if for_super { TypeId::VOID } else { instance };
        let mut env = TypeEnv::new(class_scope);
        env.subst = class_subst;

        let mut candidates = Vec::with_capacity(accessible.len());
        for (overload_index, declaration) in accessible {
            let params = match &declaration.params {
                ConstructorParams::Ast(params) => {
                    self.parameter_specs(params, &env, Some(instance))
                }
                ConstructorParams::Lowered(params) => {
                    let mut specs = Vec::with_capacity(params.len());
                    for param in params {
                        specs.push(ParamSpec {
                            ty: self.replace_this(param.ty, instance),
                            is_optional: param.is_optional && !param.is_rest,
                            is_rest: param.is_rest,
                        });
                    }
                    specs
                }
            };
            candidates.push(Candidate {
                kind: CallKind::Constructor {
                    class_symbol: symbol,
                    overload_index,
                },
                params,
                return_type,
                is_constructor: true,
                generics: generics.clone(),
                declared_generics,
            });
        }
        CalleeLookup::Candidates(candidates)
    }

    fn constructor_declarations(
        &self,
        symbol: SymbolId,
        info: &crate::ty::ClassInfo,
    ) -> Vec<ConstructorDecl> {
        if let Some(class) = self.class_decl(symbol) {
            let mut declarations = Vec::new();
            for member in &class.members {
                if let ClassMember::Constructor { access, params, .. } = member {
                    declarations.push(ConstructorDecl {
                        access: access.unwrap_or(AccessModifier::Public),
                        params: ConstructorParams::Ast(params.clone()),
                    });
                }
            }
            if !declarations.is_empty() {
                return declarations;
            }
        }
        if info.constructors.is_empty() {
            return vec![ConstructorDecl {
                access: AccessModifier::Public,
                params: ConstructorParams::Lowered(Vec::new()),
            }];
        }
        info.constructors
            .iter()
            .enumerate()
            .map(|(index, signature)| ConstructorDecl {
                access: info
                    .constructor_access
                    .get(index)
                    .copied()
                    .unwrap_or(AccessModifier::Public),
                params: ConstructorParams::Lowered(signature.params.clone()),
            })
            .collect()
    }

    fn constructor_is_accessible(&self, class_symbol: SymbolId, access: AccessModifier) -> bool {
        match access {
            AccessModifier::Public => true,
            AccessModifier::Private => self
                .classes
                .last()
                .is_some_and(|context| context.symbol == class_symbol),
            AccessModifier::Protected => match self.classes.last() {
                Some(context) => {
                    context.symbol == class_symbol
                        || self.class_is_subclass(context.symbol, class_symbol)
                }
                None => false,
            },
        }
    }

    fn collect_method_candidates(
        &mut self,
        owner: SymbolId,
        owner_args: Vec<TypeId>,
        receiver_ty: TypeId,
        name: &str,
        is_static: bool,
    ) -> Vec<Candidate> {
        let declarations = self.method_declarations(owner, name, is_static);
        if declarations.is_empty() {
            return Vec::new();
        }
        let owner_scope = self.symbol_type_scope(owner);
        let owner_subst = self.nominal_subst(owner, &owner_args);
        let mut candidates = Vec::with_capacity(declarations.len());
        for (overload_index, declaration) in declarations.iter().enumerate() {
            let scope = self.type_scope_for_params(&declaration.type_params, owner_scope);
            let mut env = TypeEnv::new(scope);
            env.subst = owner_subst.clone();
            let params = self.parameter_specs(&declaration.params, &env, Some(receiver_ty));
            let mut return_type = self.lower_return_type(
                declaration.return_type.as_ref(),
                declaration.is_async,
                &env,
                Some(receiver_ty),
            );
            if declaration.is_generator {
                let module = self.analysis.symbols.symbol(owner).module;
                if let Some(generator_type) = self
                    .generator_return_types
                    .get(&(module, declaration.span))
                    .copied()
                {
                    return_type = generator_type;
                }
            }
            let generics = self.lower_generics(&declaration.type_params, &env);
            candidates.push(Candidate {
                kind: CallKind::Method {
                    owner,
                    name: name.to_string(),
                    overload_index,
                },
                params,
                return_type,
                is_constructor: false,
                generics,
                declared_generics: declaration.type_params.len(),
            });
        }
        candidates
    }

    fn method_declarations(&self, owner: SymbolId, name: &str, is_static: bool) -> Vec<MethodDecl> {
        let info = self.analysis.symbols.symbol(owner);
        let Some(node) = info.decl_node else {
            return Vec::new();
        };
        let mut declarations = Vec::new();
        match self.decls.get(&(info.module, node)).copied() {
            Some(DeclRef::Class(class)) => {
                for member in &class.members {
                    if let ClassMember::Method {
                        is_static: member_static,
                        is_async,
                        is_generator,
                        name: member_name,
                        type_params,
                        params,
                        return_type,
                        span,
                        ..
                    } = member
                    {
                        if *member_static == is_static && member_name.name == name {
                            declarations.push(MethodDecl {
                                is_async: *is_async,
                                is_generator: *is_generator,
                                span: *span,
                                type_params: type_params.clone(),
                                params: params.clone(),
                                return_type: return_type.clone(),
                            });
                        }
                    }
                }
            }
            Some(DeclRef::Interface(interface)) if !is_static => {
                for member in &interface.members {
                    if let InterfaceMember::Method {
                        name: member_name,
                        type_params,
                        params,
                        return_type,
                        ..
                    } = member
                    {
                        if member_name.name == name {
                            declarations.push(MethodDecl {
                                is_async: false,
                                is_generator: false,
                                span: member_name.span,
                                type_params: type_params.clone(),
                                params: params.clone(),
                                return_type: return_type.clone(),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        declarations
    }

    fn class_decl(&self, symbol: SymbolId) -> Option<&'a ClassDeclaration> {
        let info = self.analysis.symbols.symbol(symbol);
        let node = info.decl_node?;
        match self.decls.get(&(info.module, node))? {
            DeclRef::Class(class) => Some(*class),
            _ => None,
        }
    }

    /// Finds the type arguments this receiver supplies for `owner`.
    fn owner_args_for_receiver(&mut self, receiver_ty: TypeId, owner: SymbolId) -> Vec<TypeId> {
        match self.arena().get(receiver_ty).clone() {
            Type::Nominal { symbol, args } => {
                if symbol == owner {
                    return args;
                }
                if self.world.registry.class(symbol).is_some() {
                    for (class_symbol, class_args) in
                        self.class_chain_with_args(symbol, args.clone())
                    {
                        if class_symbol == owner {
                            return class_args;
                        }
                        let Some(info) = self.world.registry.class(class_symbol).cloned() else {
                            continue;
                        };
                        let subst = self.nominal_subst(class_symbol, &class_args);
                        for implemented in info.implements {
                            let substituted = self.substitute_type(implemented, &subst);
                            let Some((interface, interface_args)) = self.nominal_parts(substituted)
                            else {
                                continue;
                            };
                            for (candidate, candidate_args) in
                                self.interface_closure_with_args(interface, interface_args)
                            {
                                if candidate == owner {
                                    return candidate_args;
                                }
                            }
                        }
                    }
                    Vec::new()
                } else if self.world.registry.interface(symbol).is_some() {
                    for (interface, interface_args) in
                        self.interface_closure_with_args(symbol, args)
                    {
                        if interface == owner {
                            return interface_args;
                        }
                    }
                    Vec::new()
                } else {
                    Vec::new()
                }
            }
            Type::ConstructorOf(symbol) | Type::Namespace(symbol) => {
                let params = self
                    .world
                    .registry
                    .type_params(symbol)
                    .unwrap_or(&[])
                    .to_vec();
                let mut args = Vec::with_capacity(params.len());
                for param in &params {
                    args.push(self.arena_mut().intern(Type::TypeParam {
                        symbol: param.symbol,
                        name: param.name.clone(),
                    }));
                }
                if symbol == owner {
                    return args;
                }
                for (class_symbol, class_args) in self.class_chain_with_args(symbol, args) {
                    if class_symbol == owner {
                        return class_args;
                    }
                }
                Vec::new()
            }
            Type::Intersection(members) => {
                for member in members {
                    let args = self.owner_args_for_receiver(member, owner);
                    if !args.is_empty() {
                        return args;
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    // ------------------------------------------------------------------
    // Generic and parameter lowering helpers
    // ------------------------------------------------------------------

    fn parameter_specs(
        &mut self,
        params: &[Parameter],
        env: &TypeEnv,
        this_type: Option<TypeId>,
    ) -> Vec<ParamSpec> {
        let mut specs = Vec::with_capacity(params.len());
        for param in params {
            let base = match &param.ty {
                Some(ty) => self.lower_type_in(ty, env),
                None => TypeId::UNKNOWN,
            };
            let mut ty = match this_type {
                Some(receiver) => self.replace_this(base, receiver),
                None => base,
            };
            if param.is_rest {
                specs.push(ParamSpec {
                    ty,
                    is_optional: false,
                    is_rest: true,
                });
                continue;
            }
            if param.is_optional {
                ty = self.arena_mut().optional(ty);
            }
            specs.push(ParamSpec {
                ty,
                is_optional: param.is_optional || param.default.is_some(),
                is_rest: false,
            });
        }
        specs
    }

    fn lower_return_type(
        &mut self,
        ty: Option<&TypeNode>,
        is_async: bool,
        env: &TypeEnv,
        this_type: Option<TypeId>,
    ) -> TypeId {
        let mut return_type = match ty {
            Some(node) => self.lower_type_in(node, env),
            None => TypeId::UNKNOWN,
        };
        if let Some(receiver) = this_type {
            return_type = self.replace_this(return_type, receiver);
        }
        if is_async && !self.is_promise_type(return_type) {
            return_type = self.wrap_promise(return_type);
        }
        return_type
    }

    fn lower_generics(&mut self, params: &[TypeParameter], env: &TypeEnv) -> Vec<GenericSpec> {
        let mut specs = Vec::with_capacity(params.len());
        for param in params {
            let symbol = self.world.span_symbols.get(&param.name.span).copied();
            let constraint = param
                .constraint
                .as_ref()
                .map(|ty| self.lower_type_in(ty, env));
            let default = param.default.as_ref().map(|ty| self.lower_type_in(ty, env));
            specs.push(GenericSpec {
                symbol,
                constraint,
                default,
            });
        }
        specs
    }

    fn generic_specs_from_symbols(&mut self, symbols: &[SymbolId]) -> Vec<GenericSpec> {
        let mut specs = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            let mut spec = GenericSpec {
                symbol: Some(*symbol),
                constraint: None,
                default: None,
            };
            if let Some(param) = self.find_type_param_decl(*symbol) {
                let scope = self
                    .world
                    .type_param_scopes
                    .get(symbol)
                    .copied()
                    .unwrap_or(self.module_scope);
                let env = TypeEnv::new(scope);
                spec.constraint = param
                    .constraint
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, &env));
                spec.default = param
                    .default
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, &env));
            }
            specs.push(spec);
        }
        specs
    }

    fn find_type_param_decl(&self, symbol: SymbolId) -> Option<TypeParameter> {
        let find = |params: &[TypeParameter]| -> Option<TypeParameter> {
            params
                .iter()
                .find(|param| self.world.span_symbols.get(&param.name.span) == Some(&symbol))
                .cloned()
        };
        for decl in self.decls.values() {
            let found = match decl {
                DeclRef::Function(function) => find(&function.type_params),
                DeclRef::Class(class) => find(&class.type_params).or_else(|| {
                    class.members.iter().find_map(|member| match member {
                        ClassMember::Method { type_params, .. } => find(type_params),
                        _ => None,
                    })
                }),
                DeclRef::Interface(interface) => find(&interface.type_params).or_else(|| {
                    interface.members.iter().find_map(|member| match member {
                        InterfaceMember::Method { type_params, .. }
                        | InterfaceMember::CallSignature { type_params, .. }
                        | InterfaceMember::ConstructSignature { type_params, .. } => {
                            find(type_params)
                        }
                        _ => None,
                    })
                }),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // Argument preparation and matching
    // ------------------------------------------------------------------

    fn preview_type(&mut self, expr: &Expr) -> TypeId {
        let mark = self.result.diagnostics.len();
        let ty = self.synth_expr(expr);
        self.result.diagnostics.truncate(mark);
        ty
    }

    fn prepare_arguments(
        &mut self,
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
    ) -> Vec<ArgInfo> {
        let mut infos = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let ty = self.preview_type(&arg.expr);
            if arg.is_spread {
                if let Type::Tuple { elements, .. } = self.arena().get(ty).clone() {
                    for element in elements {
                        let element_ty = if element.is_rest {
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN)
                        } else {
                            element.ty
                        };
                        infos.push(ArgInfo {
                            ty: element_ty,
                            is_spread: false,
                            is_trailing: false,
                            expr_index: Some(index),
                            from_tuple_spread: true,
                        });
                    }
                    continue;
                }
                if !self.is_spread_iterable(ty) {
                    if ty != TypeId::UNKNOWN && ty != TypeId::ERROR {
                        let display = self.display(ty);
                        self.error(
                            "E3057",
                            format!("type `{display}` is not iterable in a spread position"),
                            arg.span,
                        );
                    }
                    infos.push(ArgInfo {
                        ty: TypeId::ERROR,
                        is_spread: true,
                        is_trailing: false,
                        expr_index: Some(index),
                        from_tuple_spread: false,
                    });
                } else {
                    infos.push(ArgInfo {
                        ty,
                        is_spread: true,
                        is_trailing: false,
                        expr_index: Some(index),
                        from_tuple_spread: false,
                    });
                }
            } else {
                infos.push(ArgInfo {
                    ty,
                    is_spread: false,
                    is_trailing: false,
                    expr_index: Some(index),
                    from_tuple_spread: false,
                });
            }
        }
        if trailing_closure.is_some() {
            infos.push(ArgInfo {
                ty: TypeId::UNKNOWN,
                is_spread: false,
                is_trailing: true,
                expr_index: None,
                from_tuple_spread: false,
            });
        }
        infos
    }

    fn is_spread_iterable(&self, ty: TypeId) -> bool {
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR | TypeId::NEVER) {
            return true;
        }
        self.array_element_of(ty).is_some()
            || self.is_string_like(ty)
            || matches!(self.arena().get(ty), Type::Tuple { .. })
    }

    fn match_candidate(
        &mut self,
        candidate: &Candidate,
        infos: &[ArgInfo],
        explicit_type_args: &[TypeId],
        expected: Option<TypeId>,
    ) -> Result<MatchOutcome, RejectReason> {
        if explicit_type_args.len() > candidate.declared_generics {
            return Err(RejectReason::ExplicitArity);
        }
        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = HashMap::new();
        for (index, argument) in explicit_type_args.iter().enumerate() {
            if let Some(symbol) = candidate
                .generics
                .get(index)
                .and_then(|generic| generic.symbol)
            {
                subst.insert(symbol, *argument);
            }
        }
        if let Some(expected) = expected {
            let mut trial = subst.clone();
            if self.unify_inner(
                candidate.return_type,
                expected,
                &generic_symbols,
                &mut trial,
                0,
            ) {
                subst = trial;
            }
        }
        let mut outcome = MatchOutcome {
            subst,
            omitted: 0,
            uses_rest: false,
            adaptations: 0,
            arg_params: Vec::with_capacity(infos.len()),
            trailing_param: None,
        };
        let mut param_index = 0usize;
        for info in infos {
            if info.is_trailing {
                let Some((param_ref, next)) = self.place_trailing_closure(
                    candidate,
                    param_index,
                    &generic_symbols,
                    &mut outcome,
                ) else {
                    return Err(RejectReason::NoMatch);
                };
                outcome.trailing_param = Some(param_ref);
                outcome.arg_params.push(Some(param_ref));
                param_index = next;
                continue;
            }
            if info.is_spread {
                if !self.place_spread_argument(
                    candidate,
                    info.ty,
                    &generic_symbols,
                    &mut outcome,
                    &mut param_index,
                ) {
                    return Err(RejectReason::NoMatch);
                }
                outcome.arg_params.push(None);
                continue;
            }
            let Some(param) = candidate.params.get(param_index).copied() else {
                return Err(RejectReason::NoMatch);
            };
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let mut trial = outcome.subst.clone();
                if !self.unify_inner(raw, info.ty, &generic_symbols, &mut trial, 0) {
                    return Err(RejectReason::NoMatch);
                }
                outcome.subst = trial;
                outcome.uses_rest = true;
                outcome.arg_params.push(Some(ParamRef::Rest(param_index)));
                continue;
            }
            let expected_ty = self.substitute_type(param.ty, &outcome.subst);
            if self.literal_adapts_to(info.ty, expected_ty) {
                outcome.adaptations += 1;
            }
            let mut trial = outcome.subst.clone();
            if !self.unify_inner(param.ty, info.ty, &generic_symbols, &mut trial, 0) {
                return Err(RejectReason::NoMatch);
            }
            outcome.subst = trial;
            outcome.arg_params.push(Some(ParamRef::Fixed(param_index)));
            param_index += 1;
        }
        while let Some(param) = candidate.params.get(param_index).copied() {
            if param.is_rest {
                break;
            }
            if param.is_optional {
                outcome.omitted += 1;
                param_index += 1;
            } else {
                return Err(RejectReason::NoMatch);
            }
        }
        Ok(outcome)
    }

    fn place_trailing_closure(
        &mut self,
        candidate: &Candidate,
        start: usize,
        generics: &HashSet<SymbolId>,
        outcome: &mut MatchOutcome,
    ) -> Option<(ParamRef, usize)> {
        let mut index = start;
        while let Some(param) = candidate.params.get(index).copied() {
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let substituted = self.substitute_type(raw, &outcome.subst);
                if self.is_trailing_closure_target(substituted, generics) {
                    outcome.uses_rest = true;
                    return Some((ParamRef::Rest(index), index + 1));
                }
                return None;
            }
            let substituted = self.substitute_type(param.ty, &outcome.subst);
            if self.is_trailing_closure_target(substituted, generics) {
                return Some((ParamRef::Fixed(index), index + 1));
            }
            if param.is_optional {
                outcome.omitted += 1;
                index += 1;
                continue;
            }
            return None;
        }
        None
    }

    fn is_trailing_closure_target(&mut self, ty: TypeId, generics: &HashSet<SymbolId>) -> bool {
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR | TypeId::NEVER) {
            return true;
        }
        match self.arena().get(ty).clone() {
            Type::TypeParam { symbol, .. } => {
                if generics.contains(&symbol) {
                    return true;
                }
                match self
                    .find_type_param_decl(symbol)
                    .and_then(|param| param.constraint)
                {
                    Some(constraint) => {
                        let scope = self
                            .world
                            .type_param_scopes
                            .get(&symbol)
                            .copied()
                            .unwrap_or(self.module_scope);
                        let env = TypeEnv::new(scope);
                        let lowered = self.lower_type_in(&constraint, &env);
                        self.is_trailing_closure_target(lowered, generics)
                    }
                    None => true,
                }
            }
            Type::Union(members) | Type::Intersection(members) => members
                .iter()
                .any(|member| self.is_trailing_closure_target(*member, generics)),
            _ => match self.callable_of_type(ty) {
                Some(callable) => {
                    !callable.is_async
                        && callable
                            .params
                            .iter()
                            .filter(|param| !param.is_optional && !param.is_rest)
                            .count()
                            == 0
                }
                None => false,
            },
        }
    }

    fn place_spread_argument(
        &mut self,
        candidate: &Candidate,
        spread_ty: TypeId,
        generics: &HashSet<SymbolId>,
        outcome: &mut MatchOutcome,
        param_index: &mut usize,
    ) -> bool {
        let element_ty = if matches!(spread_ty, TypeId::UNKNOWN | TypeId::ERROR) {
            TypeId::UNKNOWN
        } else if let Some(element) = self.array_element_of(spread_ty) {
            element
        } else if self.is_string_like(spread_ty) {
            self.string_type()
        } else {
            TypeId::UNKNOWN
        };
        if element_ty == TypeId::UNKNOWN || element_ty == TypeId::ERROR {
            while let Some(param) = candidate.params.get(*param_index).copied() {
                if param.is_rest {
                    outcome.uses_rest = true;
                    *param_index += 1;
                    break;
                }
                if param.is_optional {
                    outcome.omitted += 1;
                }
                *param_index += 1;
            }
            outcome.uses_rest = true;
            return true;
        }

        let mut matched_any = false;
        while let Some(param) = candidate.params.get(*param_index).copied() {
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let mut trial = outcome.subst.clone();
                if !self.unify_inner(raw, element_ty, generics, &mut trial, 0) {
                    break;
                }
                outcome.subst = trial;
                outcome.uses_rest = true;
                *param_index += 1;
                matched_any = true;
                break;
            }
            let mut trial = outcome.subst.clone();
            if !self.unify_inner(param.ty, element_ty, generics, &mut trial, 0) {
                break;
            }
            outcome.subst = trial;
            let expected = self.substitute_type(param.ty, &outcome.subst);
            if self.literal_adapts_to(element_ty, expected) {
                outcome.adaptations += 1;
            }
            *param_index += 1;
            matched_any = true;
            if candidate.params.get(*param_index).is_none() {
                outcome.uses_rest = true;
                break;
            }
        }
        matched_any
    }

    // ------------------------------------------------------------------
    // Overload selection
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn select_candidate(
        &mut self,
        candidates: &[Candidate],
        infos: &[ArgInfo],
        explicit_type_args: &[TypeId],
        expected: Option<TypeId>,
        span: Span,
        label: &str,
    ) -> Option<(Candidate, MatchOutcome)> {
        let max_declared = candidates
            .iter()
            .map(|candidate| candidate.declared_generics)
            .max()
            .unwrap_or(0);
        if explicit_type_args.len() > max_declared {
            let message = format!(
                "expected at most {max_declared} type argument(s), found {}",
                explicit_type_args.len()
            );
            self.error("E3054", message, span);
            return None;
        }
        let mut matched: Vec<(usize, MatchOutcome)> = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            match self.match_candidate(candidate, infos, explicit_type_args, expected) {
                Ok(outcome) => matched.push((index, outcome)),
                Err(RejectReason::ExplicitArity) | Err(RejectReason::NoMatch) => {}
            }
        }
        if matched.is_empty() {
            let message = if candidates.len() > 1 {
                format!("no overload of `{label}` matches these arguments")
            } else {
                format!("no matching call to `{label}`")
            };
            self.error("E3058", message, span);
            return None;
        }
        let best_rank = matched
            .iter()
            .map(|(candidate_index, outcome)| match_rank(&candidates[*candidate_index], outcome))
            .min()
            .expect("matched is non-empty");
        let tied: Vec<usize> = matched
            .iter()
            .enumerate()
            .filter(|(_, (candidate_index, outcome))| {
                match_rank(&candidates[*candidate_index], outcome) == best_rank
            })
            .map(|(position, _)| position)
            .collect();
        let winner = if tied.len() == 1 {
            tied[0]
        } else {
            let mut survivors = Vec::new();
            for &position in &tied {
                let mut dominates_all = true;
                for &other in &tied {
                    if other == position {
                        continue;
                    }
                    let (left_index, left) = &matched[position];
                    let (right_index, right) = &matched[other];
                    if !self.outcome_dominates(
                        &candidates[*left_index],
                        left,
                        &candidates[*right_index],
                        right,
                        infos,
                    ) {
                        dominates_all = false;
                        break;
                    }
                }
                if dominates_all {
                    survivors.push(position);
                }
            }
            if survivors.len() == 1 {
                survivors[0]
            } else {
                let message = format!("call to `{label}` is ambiguous between multiple overloads");
                self.error("E3053", message, span);
                return None;
            }
        };
        let (candidate_index, outcome) = &matched[winner];
        Some((candidates[*candidate_index].clone(), outcome.clone()))
    }

    fn outcome_dominates(
        &mut self,
        left_candidate: &Candidate,
        left: &MatchOutcome,
        right_candidate: &Candidate,
        right: &MatchOutcome,
        infos: &[ArgInfo],
    ) -> bool {
        let mut strict = false;
        for position in 0..infos.len() {
            let Some(left_ref) = left.arg_params.get(position).copied().flatten() else {
                continue;
            };
            let Some(right_ref) = right.arg_params.get(position).copied().flatten() else {
                continue;
            };
            let left_raw = self.raw_param_type(left_candidate, left_ref);
            let right_raw = self.raw_param_type(right_candidate, right_ref);
            let left_ty = self.substitute_type(left_raw, &left.subst);
            let right_ty = self.substitute_type(right_raw, &right.subst);
            if self.is_equivalent(left_ty, right_ty) {
                continue;
            }
            if self.is_assignable(left_ty, right_ty) {
                strict = true;
            } else {
                return false;
            }
        }
        strict
    }

    // ------------------------------------------------------------------
    // Completing the selected call
    // ------------------------------------------------------------------

    fn lower_type_arguments(&mut self, type_args: &[TypeNode]) -> Vec<TypeId> {
        let mut lowered = Vec::with_capacity(type_args.len());
        for ty in type_args {
            lowered.push(self.lower_type(ty));
        }
        lowered
    }

    fn report_not_callable(&mut self, ty: TypeId, is_new: bool, span: Span) {
        let display = if ty == TypeId::UNKNOWN {
            "unknown".to_string()
        } else {
            self.display(ty)
        };
        let message = if is_new {
            format!("value of type `{display}` is not a constructor")
        } else {
            format!("value of type `{display}` is not callable")
        };
        self.error("E3047", message, span);
    }

    fn check_arguments_untyped(&mut self, args: &[Argument], trailing_closure: Option<&BlockStmt>) {
        for arg in args {
            self.check_expr(&arg.expr, None);
        }
        if let Some(block) = trailing_closure {
            self.check_closure_value(block, None);
        }
    }

    fn check_expressions_untyped(&mut self, expressions: &[&Expr]) {
        for expression in expressions {
            self.check_expr(expression, None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_call(
        &mut self,
        expr: &Expr,
        candidate: &Candidate,
        mut subst: HashMap<SymbolId, TypeId>,
        optional_result: bool,
        is_optional: bool,
        is_super: bool,
    ) -> TypeId {
        self.finalize_generics(candidate, &mut subst, expr.span);
        let mut return_type = self.substitute_type(candidate.return_type, &subst);
        if is_super {
            return_type = TypeId::VOID;
        }
        if is_optional || optional_result {
            return_type = self.arena_mut().optional(return_type);
        }
        self.record_call(expr, candidate.kind.clone().into_resolved());
        return_type
    }

    fn finalize_generics(
        &mut self,
        candidate: &Candidate,
        subst: &mut HashMap<SymbolId, TypeId>,
        span: Span,
    ) {
        for generic in &candidate.generics {
            let Some(symbol) = generic.symbol else {
                continue;
            };
            let needs_value = subst
                .get(&symbol)
                .is_none_or(|ty| *ty == TypeId::UNKNOWN || *ty == TypeId::ERROR);
            if !needs_value {
                continue;
            }
            let value = match generic.default {
                Some(default) => self.substitute_type(default, subst),
                None => TypeId::UNKNOWN,
            };
            subst.insert(symbol, value);
        }
        for generic in &candidate.generics {
            let Some(symbol) = generic.symbol else {
                continue;
            };
            let Some(constraint) = generic.constraint else {
                continue;
            };
            let Some(bound) = subst.get(&symbol).copied() else {
                continue;
            };
            if bound == TypeId::UNKNOWN || bound == TypeId::ERROR {
                continue;
            }
            let constraint = self.substitute_type(constraint, subst);
            if constraint == TypeId::UNKNOWN || constraint == TypeId::ERROR {
                continue;
            }
            if !self.is_assignable(bound, constraint) {
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                let found = self.display(bound);
                let wanted = self.display(constraint);
                self.error(
                    "E3052",
                    format!(
                        "type argument `{name}` = `{found}` does not satisfy constraint `{wanted}`"
                    ),
                    span,
                );
            }
        }
    }

    fn argument_expected_type(
        &mut self,
        candidate: &Candidate,
        param_ref: Option<ParamRef>,
        raw: TypeId,
        generic_symbols: &HashSet<SymbolId>,
        subst: &HashMap<SymbolId, TypeId>,
        expr: &Expr,
    ) -> Option<TypeId> {
        if is_nullish_literal(expr) {
            return None;
        }
        let mut erased = self.erase_unbound_generics(raw, generic_symbols, subst);
        if let Some(param_ref) = param_ref {
            if self.param_is_optional(candidate, param_ref) {
                erased = self.strip_nullish(erased);
            }
        }
        self.usable_expected(erased)
    }

    fn usable_expected(&self, ty: TypeId) -> Option<TypeId> {
        if ty == TypeId::UNKNOWN || ty == TypeId::ERROR || ty == TypeId::NEVER {
            None
        } else {
            Some(ty)
        }
    }

    fn raw_param_type(&self, candidate: &Candidate, param_ref: ParamRef) -> TypeId {
        match param_ref {
            ParamRef::Fixed(index) => candidate
                .params
                .get(index)
                .map(|param| param.ty)
                .unwrap_or(TypeId::ERROR),
            ParamRef::Rest(index) => candidate
                .params
                .get(index)
                .map(|param| self.rest_element(param.ty))
                .unwrap_or(TypeId::ERROR),
        }
    }

    fn param_is_optional(&self, candidate: &Candidate, param_ref: ParamRef) -> bool {
        match param_ref {
            ParamRef::Fixed(index) => candidate
                .params
                .get(index)
                .is_some_and(|param| param.is_optional && !param.is_rest),
            ParamRef::Rest(_) => false,
        }
    }

    fn rest_element(&self, ty: TypeId) -> TypeId {
        self.arena().array_element(ty).unwrap_or(ty)
    }

    // ------------------------------------------------------------------
    // Trailing closure checking
    // ------------------------------------------------------------------

    /// Checks a trailing closure block, binding any parameters taken from the
    /// expected callable type and inferring its result.
    pub(crate) fn check_closure_value(
        &mut self,
        block: &BlockStmt,
        expected: Option<TypeId>,
    ) -> TypeId {
        let expected_callable = expected.and_then(|ty| self.callable_of_type(ty));
        let expected_params = expected_callable
            .as_ref()
            .map(|callable| callable.params.clone())
            .unwrap_or_default();
        let expected_return = expected_callable
            .as_ref()
            .map(|callable| callable.return_type);
        let body_expected =
            expected_return.filter(|ty| *ty != TypeId::UNKNOWN && *ty != TypeId::ERROR);

        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = true;
        self.push_locals();
        for param in &expected_params {
            if param.name.is_empty() {
                continue;
            }
            self.bind_local(
                &param.name,
                LocalBinding {
                    symbol: None,
                    ty: param.ty,
                    mutable: true,
                },
            );
        }
        self.returns.push(ReturnContext {
            body_return: body_expected.unwrap_or(TypeId::UNKNOWN),
            is_constructor: false,
            inferred_returns: Vec::new(),
            generator: None,
        });
        let tail = self.check_block_with_tail(block, body_expected);
        let context = self
            .returns
            .pop()
            .expect("closure return context was pushed");
        self.pop_locals();
        self.in_trailing_closure = saved_trailing;

        let mut returned = context.inferred_returns;
        if let Some(tail) = tail {
            returned.push(tail);
        }
        let return_type = if let Some(expected) = body_expected {
            if !self.accepts_no_return(expected)
                && tail.is_none()
                && !block_returns(block)
                && !returned.iter().any(|ty| self.is_assignable(*ty, expected))
            {
                let wanted = self.display(expected);
                self.error(
                    "E3063",
                    format!("closure is missing a return value of type `{wanted}`"),
                    block.span,
                );
            }
            expected
        } else if returned.is_empty() {
            TypeId::VOID
        } else {
            let widened: Vec<TypeId> = returned
                .into_iter()
                .map(|ty| self.widen_literal(ty))
                .collect();
            self.arena_mut().union(&widened)
        };
        let callable = CallableType {
            is_constructor: false,
            is_async: false,
            type_params: Vec::new(),
            params: expected_params,
            return_type,
        };
        self.arena_mut().intern(Type::Callable(callable))
    }

    // ------------------------------------------------------------------
    // Generic unification and literal adaptation
    // ------------------------------------------------------------------

    fn unify_inner(
        &mut self,
        pattern: TypeId,
        actual: TypeId,
        generics: &HashSet<SymbolId>,
        subst: &mut HashMap<SymbolId, TypeId>,
        depth: usize,
    ) -> bool {
        if depth > 32 {
            return true;
        }
        if matches!(pattern, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            || matches!(actual, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
        {
            return true;
        }
        if pattern == actual {
            return true;
        }
        let pattern = self.substitute_type(pattern, subst);
        if pattern == actual {
            return true;
        }
        if let Type::TypeParam { symbol, .. } = self.arena().get(pattern).clone() {
            if generics.contains(&symbol) {
                let bound = self.widen_literal(actual);
                if let Some(existing) = subst.get(&symbol).copied() {
                    if existing == TypeId::UNKNOWN || existing == TypeId::ERROR {
                        subst.insert(symbol, bound);
                        return true;
                    }
                    return self.is_assignable(bound, existing)
                        || self.is_assignable(existing, bound);
                }
                subst.insert(symbol, bound);
                return true;
            }
            return self.is_assignable(actual, pattern);
        }
        if matches!(self.arena().get(pattern), Type::Literal(_)) {
            return self.literal_adapts_to(actual, pattern) || self.is_assignable(actual, pattern);
        }
        match self.arena().get(pattern).clone() {
            Type::Nominal { symbol, args } => {
                if self.literal_adapts_to(actual, pattern) {
                    return true;
                }
                if let Some((actual_symbol, actual_args)) = self.nominal_parts(actual) {
                    if actual_symbol == symbol && actual_args.len() == args.len() {
                        for (pattern_arg, actual_arg) in args.iter().zip(actual_args.iter()) {
                            if !self.unify_inner(
                                *pattern_arg,
                                *actual_arg,
                                generics,
                                subst,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        return true;
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Tuple {
                elements: pattern_elements,
                ..
            } => {
                match self.arena().get(actual).clone() {
                    Type::Tuple {
                        elements: actual_elements,
                        ..
                    } if pattern_elements.len() == actual_elements.len() => {
                        for (pattern_element, actual_element) in
                            pattern_elements.iter().zip(actual_elements.iter())
                        {
                            let pattern_ty = if pattern_element.is_rest {
                                self.rest_element(pattern_element.ty)
                            } else {
                                pattern_element.ty
                            };
                            let actual_ty = if actual_element.is_rest {
                                self.rest_element(actual_element.ty)
                            } else {
                                actual_element.ty
                            };
                            if !self.unify_inner(pattern_ty, actual_ty, generics, subst, depth + 1)
                            {
                                return false;
                            }
                        }
                        return true;
                    }
                    _ => {
                        if let Some(element) = self.array_element_of(actual) {
                            for pattern_element in &pattern_elements {
                                let pattern_ty = if pattern_element.is_rest {
                                    self.rest_element(pattern_element.ty)
                                } else {
                                    pattern_element.ty
                                };
                                if !self.unify_inner(
                                    pattern_ty,
                                    element,
                                    generics,
                                    subst,
                                    depth + 1,
                                ) {
                                    return false;
                                }
                            }
                            return true;
                        }
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Callable(pattern_callable) => {
                if let Some(actual_callable) = self.callable_of_type(actual) {
                    if actual_callable.params.len() <= pattern_callable.params.len() {
                        for (pattern_param, actual_param) in pattern_callable
                            .params
                            .iter()
                            .zip(actual_callable.params.iter())
                        {
                            if !self.unify_inner(
                                actual_param.ty,
                                pattern_param.ty,
                                generics,
                                subst,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        if !self.unify_inner(
                            pattern_callable.return_type,
                            actual_callable.return_type,
                            generics,
                            subst,
                            depth + 1,
                        ) {
                            return false;
                        }
                        return true;
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Union(members) => {
                for member in members {
                    let mut trial = subst.clone();
                    if self.unify_inner(member, actual, generics, &mut trial, depth + 1) {
                        *subst = trial;
                        return true;
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Intersection(members) => {
                let generic_members: Vec<TypeId> = members
                    .iter()
                    .copied()
                    .filter(|member| self.contains_generic(*member, generics))
                    .collect();
                if generic_members.is_empty() {
                    return self.is_assignable(actual, pattern);
                }
                let mut trial = subst.clone();
                for member in generic_members {
                    if !self.unify_inner(member, actual, generics, &mut trial, depth + 1) {
                        return false;
                    }
                }
                *subst = trial;
                true
            }
            _ => self.is_assignable(actual, pattern),
        }
    }

    fn literal_adapts_to(&self, actual: TypeId, pattern: TypeId) -> bool {
        let Type::Literal(value) = self.arena().get(actual) else {
            return false;
        };
        let Type::Nominal { symbol, .. } = self.arena().get(pattern) else {
            return false;
        };
        match value {
            LiteralTypeValue::Int(value) => {
                self.is_float_nominal(*symbol)
                    || self
                        .well_known()
                        .int_range(*symbol)
                        .is_some_and(|(low, high)| *value >= low && *value <= high)
            }
            LiteralTypeValue::FloatBits(_) => self.is_float_nominal(*symbol),
            _ => false,
        }
    }

    fn contains_generic(&self, ty: TypeId, generics: &HashSet<SymbolId>) -> bool {
        self.contains_generic_inner(ty, generics, 0)
    }

    fn contains_generic_inner(
        &self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        depth: usize,
    ) -> bool {
        if depth > 32 {
            return false;
        }
        match self.arena().get(ty) {
            Type::TypeParam { symbol, .. } => generics.contains(symbol),
            Type::Nominal { args, .. } => args
                .iter()
                .any(|arg| self.contains_generic_inner(*arg, generics, depth + 1)),
            Type::Union(members) | Type::Intersection(members) => members
                .iter()
                .any(|member| self.contains_generic_inner(*member, generics, depth + 1)),
            Type::Tuple { elements, .. } => elements
                .iter()
                .any(|element| self.contains_generic_inner(element.ty, generics, depth + 1)),
            Type::Callable(callable) => {
                callable
                    .params
                    .iter()
                    .any(|param| self.contains_generic_inner(param.ty, generics, depth + 1))
                    || self.contains_generic_inner(callable.return_type, generics, depth + 1)
            }
            _ => false,
        }
    }

    fn erase_unbound_generics(
        &mut self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        subst: &HashMap<SymbolId, TypeId>,
    ) -> TypeId {
        let substituted = self.substitute_type(ty, subst);
        self.erase_type_params(substituted, generics, 0)
    }

    fn erase_type_params(
        &mut self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        depth: usize,
    ) -> TypeId {
        if depth > 32 {
            return ty;
        }
        match self.arena().get(ty).clone() {
            Type::TypeParam { symbol, .. } if generics.contains(&symbol) => TypeId::UNKNOWN,
            Type::Nominal { symbol, args } => {
                let args: Vec<TypeId> = args
                    .into_iter()
                    .map(|arg| self.erase_type_params(arg, generics, depth + 1))
                    .collect();
                self.arena_mut().nominal(symbol, args)
            }
            Type::Union(members) => {
                let members: Vec<TypeId> = members
                    .into_iter()
                    .map(|member| self.erase_type_params(member, generics, depth + 1))
                    .collect();
                self.arena_mut().union(&members)
            }
            Type::Intersection(members) => {
                let members: Vec<TypeId> = members
                    .into_iter()
                    .map(|member| self.erase_type_params(member, generics, depth + 1))
                    .collect();
                self.arena_mut().intersection(&members)
            }
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let elements = elements
                    .into_iter()
                    .map(|mut element| {
                        element.ty = self.erase_type_params(element.ty, generics, depth + 1);
                        element
                    })
                    .collect();
                self.arena_mut().intern(Type::Tuple {
                    is_readonly,
                    elements,
                })
            }
            Type::Callable(callable) => {
                let params = callable
                    .params
                    .into_iter()
                    .map(|mut param| {
                        param.ty = self.erase_type_params(param.ty, generics, depth + 1);
                        param
                    })
                    .collect();
                let return_type = self.erase_type_params(callable.return_type, generics, depth + 1);
                self.arena_mut().intern(Type::Callable(CallableType {
                    params,
                    return_type,
                    ..callable
                }))
            }
            _ => ty,
        }
    }
}

/// Ranks overloads: non-generic beats generic, fewer omitted defaults beats
/// more, fixed parameters beat rest, and fewer literal adaptations beat more.
fn match_rank(candidate: &Candidate, outcome: &MatchOutcome) -> (u8, usize, u8, usize) {
    (
        u8::from(candidate.declared_generics > 0),
        outcome.omitted,
        u8::from(outcome.uses_rest),
        outcome.adaptations,
    )
}

/// Whether `expr` is a direct `null` or `undefined` literal.
fn is_nullish_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Literal(literal) => {
            matches!(literal.kind, LiteralKind::Null | LiteralKind::Undefined)
        }
        ExprKind::Paren(inner) => is_nullish_literal(inner),
        _ => false,
    }
}
