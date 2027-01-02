//! Callee resolution for identifiers, members, constructors, and `super`.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{ClassDeclaration, Expr, ExprKind, Ident};

use super::super::{DeclRef, TypeChecker};
use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::arena::{Type, TypeId};

use super::{
    CallKind, CalleeLookup, CalleeResolution, Candidate, ConstructorArgs, GenericSpec, ParamSpec,
};

impl<'a> TypeChecker<'a> {
    pub(super) fn resolve_callee(
        &mut self,
        callee: &Expr,
        is_new: bool,
        optional_call: bool,
    ) -> CalleeResolution {
        match &callee.kind {
            ExprKind::Paren(inner) => {
                let resolution = self.resolve_callee(inner, is_new, optional_call);
                if let Some(ty) = self
                    .result
                    .expr_types
                    .get(&(self.module, inner.id))
                    .copied()
                {
                    self.record_expr(callee, ty);
                }
                resolution
            }
            ExprKind::Ident(ident) => {
                let label = ident.name.clone();
                let lookup = self.resolve_ident_callee(callee, ident, is_new, optional_call);
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super_constructor: false,
                    label,
                }
            }
            ExprKind::Super => {
                if let Some(super_type) = self.classes.last().and_then(|context| context.super_type)
                {
                    self.record_expr(callee, super_type);
                }
                let lookup = self.resolve_super_constructor(callee.span);
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super_constructor: true,
                    label: "super".to_string(),
                }
            }
            ExprKind::Member {
                object,
                property,
                optional,
            } => self.resolve_member_callee(
                callee,
                object,
                property,
                *optional,
                is_new,
                optional_call,
            ),
            _ => {
                let ty = self.synth_expr(callee);
                let ty = if optional_call {
                    self.strip_nullish(ty)
                } else {
                    ty
                };
                let lookup = self.candidates_from_value_type(ty, is_new, callee.span);
                let label = if ty == TypeId::UNKNOWN {
                    "expression".to_string()
                } else {
                    self.display(ty)
                };
                CalleeResolution {
                    lookup,
                    optional_result: false,
                    is_super_constructor: false,
                    label,
                }
            }
        }
    }

    fn resolve_ident_callee(
        &mut self,
        callee: &Expr,
        ident: &Ident,
        is_new: bool,
        optional_call: bool,
    ) -> CalleeLookup {
        let symbol = self.resolve_ident_symbol(callee.id, ident);
        let local = if let Some(symbol) = symbol {
            self.local_by_symbol(symbol)
        } else {
            self.lookup_local(&ident.name)
        };
        if local.is_some()
            || symbol.is_some_and(|symbol| {
                matches!(
                    self.analysis.symbols.symbol(symbol).kind,
                    SymbolKind::Variable(_) | SymbolKind::Parameter
                )
            })
        {
            let ty = self.synth_expr(callee);
            let ty = if optional_call {
                self.strip_nullish(ty)
            } else {
                ty
            };
            return self.candidates_from_value_type(ty, is_new, callee.span);
        }
        let Some(symbol) = symbol else {
            return CalleeLookup::Unknown;
        };
        let ty = self.symbol_value_type(symbol);
        self.record_expr(callee, ty);
        self.callee_from_symbol(symbol, is_new, callee.span)
    }

    pub(super) fn callee_from_symbol(
        &mut self,
        symbol: SymbolId,
        is_new: bool,
        span: Span,
    ) -> CalleeLookup {
        self.check_macro_context_use(symbol, span);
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

    pub(super) fn resolve_super_constructor(&mut self, span: Span) -> CalleeLookup {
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
        optional_call: bool,
    ) -> CalleeResolution {
        let label = property.name.clone();
        let namespace_symbol = self.resolve_namespace_member(callee, object, property);
        if let Some(symbol) = namespace_symbol {
            if let Some(parent) = self.object_symbol_of_expr(object) {
                if self.world.registry.class(parent).is_some() {
                    if let Some((lookup, ty)) = self.static_member_callee(parent, property, is_new)
                    {
                        self.record_expr(callee, ty);
                        return CalleeResolution {
                            lookup,
                            optional_result: false,
                            is_super_constructor: false,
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
                                    is_effect_row: tp.is_effect_row,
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
                                .params
                                .iter()
                                .map(|param| ParamSpec {
                                    ty: param.ty,
                                    is_optional: param.is_optional,
                                    is_rest: param.is_rest,
                                })
                                .collect();
                            let candidate = Candidate {
                                kind: CallKind::Callable,
                                params,
                                return_type,
                                throws: TypeId::NEVER,
                                owner_subst: HashMap::new(),
                                throws_params: Vec::new(),
                                inject_params: Vec::new(),
                                with_row_vars: Vec::new(),
                                defer_row_errors: false,
                                return_template: None,
                                is_constructor: false,
                                is_async: false,
                                declared_generics: generics.len(),
                                generics,
                            };
                            let callee_ty = self.instance_nominal(parent, Vec::new());
                            self.record_expr(callee, callee_ty);
                            return CalleeResolution {
                                lookup: CalleeLookup::Candidates(vec![candidate]),
                                optional_result: false,
                                is_super_constructor: false,
                                label,
                            };
                        }
                    }
                }
                let lookup = self.callee_from_symbol(symbol, is_new, callee.span);
                if !matches!(lookup, CalleeLookup::Unknown) {
                    let ty = self.symbol_value_type(symbol);
                    self.record_expr(callee, ty);
                    return CalleeResolution {
                        lookup,
                        optional_result: false,
                        is_super_constructor: false,
                        label,
                    };
                }
            }
        }

        let (receiver_ty, optional_result, is_super_member) =
            if matches!(object.kind, ExprKind::Super) {
                let Some(context) = self.classes.last().cloned() else {
                    self.error(
                        "E3051",
                        "`super` is only available inside a derived class member",
                        object.span,
                    );
                    return CalleeResolution {
                        lookup: CalleeLookup::Rejected,
                        optional_result: false,
                        is_super_constructor: false,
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
                        is_super_constructor: false,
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
                        is_super_constructor: false,
                        label,
                    };
                }
                if object_ty == TypeId::ERROR || object_ty == TypeId::UNKNOWN {
                    return CalleeResolution {
                        lookup: CalleeLookup::Unknown,
                        optional_result: nullable_result,
                        is_super_constructor: false,
                        label,
                    };
                }
                (object_ty, nullable_result, false)
            };

        let static_access = self.is_static_member_receiver(receiver_ty);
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
                is_super_constructor: false,
                label,
            };
        };
        if !self.check_member_access(
            found.owner,
            found.sig.access,
            property.span,
            (!is_super_member).then_some(receiver_ty),
        ) {
            return CalleeResolution {
                lookup: CalleeLookup::Rejected,
                optional_result,
                is_super_constructor: false,
                label,
            };
        }
        let owner_args = self.owner_args_for_receiver(receiver_ty, found.owner);
        let this_receiver = if is_super_member {
            self.classes
                .last()
                .map(|context| context.this_type)
                .unwrap_or(receiver_ty)
        } else {
            receiver_ty
        };
        let candidates = self.collect_method_candidates(
            found.owner,
            owner_args,
            receiver_ty,
            this_receiver,
            &property.name,
            static_access,
        );
        let read_ty = self.replace_this(found.sig.read_ty.unwrap_or(TypeId::ERROR), this_receiver);
        let callee_ty = if optional_result {
            self.arena_mut().optional(read_ty)
        } else {
            read_ty
        };
        self.record_expr(callee, callee_ty);
        if candidates.is_empty() {
            let ty = if optional_call {
                self.strip_nullish(read_ty)
            } else {
                read_ty
            };
            let lookup = self.candidates_from_value_type(ty, is_new, callee.span);
            return CalleeResolution {
                lookup,
                optional_result,
                is_super_constructor: false,
                label,
            };
        }
        CalleeResolution {
            lookup: CalleeLookup::Candidates(candidates),
            optional_result,
            is_super_constructor: false,
            label,
        }
    }

    pub(super) fn static_member_callee(
        &mut self,
        class_symbol: SymbolId,
        property: &Ident,
        is_new: bool,
    ) -> Option<(CalleeLookup, TypeId)> {
        let static_receiver = self.arena_mut().intern(Type::ConstructorOf(class_symbol));
        let found = self.lookup_member(static_receiver, &property.name, true)?;
        if !self.check_member_access(found.owner, found.sig.access, property.span, None) {
            return Some((CalleeLookup::Rejected, TypeId::ERROR));
        }
        let owner_args = self.owner_args_for_receiver(static_receiver, found.owner);
        let candidates = self.collect_method_candidates(
            found.owner,
            owner_args,
            static_receiver,
            static_receiver,
            &property.name,
            true,
        );
        let ty = found.sig.read_ty.unwrap_or(TypeId::ERROR);
        if candidates.is_empty() {
            return Some((
                self.candidates_from_value_type(ty, is_new, property.span),
                ty,
            ));
        }
        Some((CalleeLookup::Candidates(candidates), found.summary.ty))
    }

    pub(super) fn class_decl(&self, symbol: SymbolId) -> Option<&'a ClassDeclaration> {
        let info = self.analysis.symbols.symbol(symbol);
        let node = info.decl_node?;
        match self.decls.get(&(info.module, node))? {
            DeclRef::Class(class) => Some(*class),
            _ => None,
        }
    }

    /// Finds the type arguments this receiver supplies for `owner`.
    pub(super) fn owner_args_for_receiver(
        &mut self,
        receiver_ty: TypeId,
        owner: SymbolId,
    ) -> Vec<TypeId> {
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
}
