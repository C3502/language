//! Constructor overload discovery and accessibility filtering.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{AccessModifier, ClassMember, Parameter, TypeParameter};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, Type, TypeId};
use crate::ty::lower::TypeEnv;

/// Constructor parameters in declaration or lowered-registry form.
pub(super) enum ConstructorParams {
    Ast {
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
    },
    Lowered {
        type_params: Vec<SymbolId>,
        params: Vec<CallableParam>,
    },
}

/// One constructor declaration before candidate construction.
pub(super) struct ConstructorDecl {
    access: AccessModifier,
    annotations: Vec<tsp_syntax::ast::Annotation>,
    lowered_throws: TypeId,
    lowered_throws_params: Vec<usize>,
    lowered_inject_params: Vec<usize>,
    params: ConstructorParams,
}

use super::generics::callable_params_from_specs;
use super::{CallKind, CalleeLookup, Candidate, ConstructorArgs, GenericSpec, ParamSpec};

impl<'a> TypeChecker<'a> {
    pub(super) fn constructor_candidates(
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
                        is_effect_row: param.is_effect_row,
                    });
                }
                declared_generics = info.type_params.len();
            }
        }
        let instance = self.arena_mut().nominal(symbol, class_args);
        let return_type = if for_super { TypeId::VOID } else { instance };
        let mut candidates = Vec::with_capacity(accessible.len());
        for (overload_index, declaration) in accessible {
            let mut candidate_generics = generics.clone();
            let (params, throws, mut throws_params, mut inject_params) = match &declaration.params {
                ConstructorParams::Ast {
                    type_params,
                    params,
                } => {
                    let scope = self.type_scope_for_params(type_params, class_scope);
                    let mut ctor_env = TypeEnv::new(scope);
                    ctor_env.subst = class_subst.clone();
                    if !type_params.is_empty() {
                        candidate_generics.extend(self.lower_generics(type_params, &ctor_env));
                    }
                    let specs = self.parameter_specs(params, &ctor_env, Some(instance));
                    let callable_params = callable_params_from_specs(params, &specs);
                    let (throws, _) = self.annotation_throws_and_params(
                        &declaration.annotations,
                        &ctor_env,
                        false,
                        &callable_params,
                    );
                    let (_, _) = self.annotation_injects_and_params(
                        &declaration.annotations,
                        &ctor_env,
                        &callable_params,
                    );
                    let forward = self.annotation_forward_params(params, &callable_params);
                    (specs, throws, forward.clone(), forward)
                }
                ConstructorParams::Lowered {
                    type_params,
                    params,
                } => {
                    if !type_params.is_empty() {
                        let specs = self.generic_specs_from_symbols(type_params);
                        candidate_generics.extend(specs.into_iter().map(|mut spec| {
                            spec.constraint = spec
                                .constraint
                                .map(|constraint| self.substitute_type(constraint, &class_subst));
                            spec.default = spec
                                .default
                                .map(|default| self.substitute_type(default, &class_subst));
                            spec
                        }));
                    }
                    let mut specs = Vec::with_capacity(params.len());
                    for param in params {
                        let substituted = self.substitute_type(param.ty, &class_subst);
                        specs.push(ParamSpec {
                            ty: self.replace_this(substituted, instance),
                            is_optional: param.is_optional && !param.is_rest,
                            is_rest: param.is_rest,
                        });
                    }
                    let throws = self.substitute_type(declaration.lowered_throws, &class_subst);
                    (
                        specs,
                        throws,
                        declaration.lowered_throws_params.clone(),
                        declaration.lowered_inject_params.clone(),
                    )
                }
            };
            if let Some(constructor) = info.constructors.get(overload_index) {
                crate::ty::arena::merge_param_indices(
                    &mut throws_params,
                    constructor.throws_params.iter().copied(),
                );
                crate::ty::arena::merge_param_indices(
                    &mut inject_params,
                    constructor.inject_params.iter().copied(),
                );
            }
            candidates.push(Candidate {
                kind: CallKind::Constructor {
                    class_symbol: symbol,
                    overload_index,
                },
                params,
                return_type,
                throws,
                owner_subst: HashMap::new(),
                throws_params,
                inject_params,
                with_row_vars: Vec::new(),
                defer_row_errors: false,
                return_template: None,
                is_constructor: true,
                is_async: false,
                generics: candidate_generics,
                declared_generics,
            });
        }
        CalleeLookup::Candidates(candidates)
    }

    /// Maps a selected construct contract to constructor slots on compatible
    /// classes. Use signature assignability, never runtime argument tags or
    /// the interface's overload order (which need not match the class's).
    pub(super) fn construct_value_targets(&mut self, contract: TypeId) -> Vec<(SymbolId, usize)> {
        let Type::Callable(expected) = self.arena().get(contract).clone() else {
            return Vec::new();
        };
        let classes: Vec<_> = self
            .analysis
            .symbols
            .iter_symbols()
            .filter(|symbol| symbol.kind == crate::SymbolKind::Class)
            .map(|symbol| symbol.id)
            .collect();
        let mut targets = Vec::new();
        for class in classes {
            let Some(info) = self
                .world
                .registry
                .class(class)
                .filter(|info| !info.is_abstract)
            else {
                continue;
            };
            let constructors = info.constructors.clone();
            let access = info.constructor_access.clone();
            let class_params: Vec<_> = info.type_params.iter().map(|param| param.symbol).collect();
            let mut best = None;
            for (index, mut signature) in constructors.into_iter().enumerate() {
                if access
                    .get(index)
                    .is_some_and(|access| *access != AccessModifier::Public)
                {
                    continue;
                }
                let mut type_params = class_params.clone();
                for parameter in &signature.type_params {
                    if !type_params.contains(parameter) {
                        type_params.push(*parameter);
                    }
                }
                signature.type_params = type_params;
                let actual = self.arena_mut().intern(Type::Callable(signature.clone()));
                if !self.is_assignable(actual, contract) {
                    continue;
                }
                let exact = signature.params.len() == expected.params.len()
                    && signature.params.iter().zip(&expected.params).all(|(a, b)| {
                        a.is_optional == b.is_optional
                            && a.is_rest == b.is_rest
                            && crate::ty::is_equivalent(self.arena(), a.ty, b.ty)
                    });
                if exact {
                    best = Some(index);
                    break;
                }
                best.get_or_insert(index);
            }
            if let Some(index) = best {
                targets.push((class, index));
            }
        }
        targets
    }

    pub(super) fn constructor_declarations(
        &self,
        symbol: SymbolId,
        info: &crate::ty::ClassInfo,
    ) -> Vec<ConstructorDecl> {
        if let Some(class) = self.class_decl(symbol) {
            let mut declarations = Vec::new();
            for member in &class.members {
                if let ClassMember::Constructor {
                    access,
                    annotations,
                    type_params,
                    params,
                    ..
                } = member
                {
                    declarations.push(ConstructorDecl {
                        access: access.unwrap_or(AccessModifier::Public),
                        annotations: annotations.clone(),
                        lowered_throws: TypeId::NEVER,
                        lowered_throws_params: Vec::new(),
                        lowered_inject_params: Vec::new(),
                        params: ConstructorParams::Ast {
                            type_params: type_params.clone(),
                            params: params.clone(),
                        },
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
                annotations: Vec::new(),
                lowered_throws: TypeId::NEVER,
                lowered_throws_params: Vec::new(),
                lowered_inject_params: Vec::new(),
                params: ConstructorParams::Lowered {
                    type_params: Vec::new(),
                    params: Vec::new(),
                },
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
                annotations: Vec::new(),
                lowered_throws: signature.throws,
                lowered_throws_params: signature.throws_params.clone(),
                lowered_inject_params: signature.inject_params.clone(),
                params: ConstructorParams::Lowered {
                    type_params: signature.type_params.clone(),
                    params: signature.params.clone(),
                },
            })
            .collect()
    }

    pub(super) fn constructor_is_accessible(
        &self,
        class_symbol: SymbolId,
        access: AccessModifier,
    ) -> bool {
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
}
