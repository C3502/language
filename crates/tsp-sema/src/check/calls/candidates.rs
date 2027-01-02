//! Call candidate construction from functions, callable values, and methods.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{ClassMember, FunctionDeclaration, InterfaceMember};

use super::super::{DeclRef, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableType, Type, TypeId};
use crate::ty::lower::TypeEnv;

use super::generics::callable_params_from_specs;
use super::{
    CallKind, CalleeLookup, Candidate, ConstructorArgs, MethodDecl, ParamSpec, ReturnTemplate,
};

impl<'a> TypeChecker<'a> {
    pub(super) fn candidates_from_value_type(
        &mut self,
        ty: TypeId,
        is_new: bool,
        span: Span,
    ) -> CalleeLookup {
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN {
            return CalleeLookup::Unknown;
        }
        match self.arena().get(ty).clone() {
            Type::Union(members) => {
                let mut groups = Vec::new();
                for member in members {
                    match self.candidates_from_value_type(member, is_new, span) {
                        CalleeLookup::Candidates(candidates) => groups.push(candidates),
                        CalleeLookup::Union(nested) => groups.extend(nested),
                        CalleeLookup::Rejected => return CalleeLookup::Rejected,
                        CalleeLookup::Unknown | CalleeLookup::NotCallable(_) => {
                            return CalleeLookup::NotCallable(ty);
                        }
                    }
                }
                CalleeLookup::Union(groups)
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
            Type::OverloadSet(signatures) if !is_new => {
                let candidates = signatures
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, ty)| {
                        let Type::Callable(callable) = self.arena().get(ty).clone() else {
                            return None;
                        };
                        let mut candidate = self.candidate_from_callable(callable, None);
                        candidate.kind = CallKind::OverloadValue(index);
                        Some(candidate)
                    })
                    .collect();
                CalleeLookup::Candidates(candidates)
            }
            Type::Callable(callable) => {
                if is_new && !callable.is_constructor {
                    return CalleeLookup::NotCallable(ty);
                }
                let mut candidate = self.candidate_from_callable(callable, None);
                if is_new {
                    candidate.kind = CallKind::ConstructValue(ty);
                }
                CalleeLookup::Candidates(vec![candidate])
            }
            Type::Nominal { symbol, args } => {
                if let Some(info) = self.world.registry.interface(symbol).cloned() {
                    // A construct-signature interface is a first-class
                    // constructor value.  It is callable with either
                    // `new ctor(...)` or `ctor(...)`; retain the constructor
                    // candidate kind for the ordinary-call spelling so the
                    // IR still allocates and initializes the class.
                    let use_construct = is_new || info.call_signatures.is_empty();
                    let signatures = if use_construct {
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
                        let mut candidate =
                            self.candidate_from_callable(substituted.clone(), Some(ty));
                        if use_construct {
                            let signature = self.arena_mut().intern(Type::Callable(substituted));
                            candidate.kind = CallKind::ConstructValue(signature);
                        }
                        candidates.push(candidate);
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

    pub(super) fn candidate_from_callable(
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
            throws: callable.throws,
            owner_subst: HashMap::new(),
            throws_params: callable.throws_params,
            inject_params: callable.inject_params,
            defer_row_errors: callable.is_async || !callable.with_row_vars.is_empty(),
            with_row_vars: callable.with_row_vars,
            return_template: None,
            is_constructor: callable.is_constructor,
            is_async: callable.is_async,
            generics,
            declared_generics,
        }
    }

    pub(super) fn function_candidates(&mut self, symbol: SymbolId) -> CalleeLookup {
        let info = self.analysis.symbols.symbol(symbol).clone();
        let base_scope = self.symbol_binding_scope(symbol);
        let mut candidates = Vec::new();
        for (overload_index, node) in info.overloads.iter().enumerate() {
            let Some(DeclRef::Function(function)) = self.decls.get(&(info.module, *node)).copied()
            else {
                continue;
            };
            let function: FunctionDeclaration = function.clone();
            if info.module == self.module
                && function.return_type.is_none()
                && function.body.is_some()
            {
                self.ensure_function_body_checked(&function);
            }
            let scope = self.type_scope_for_params(&function.type_params, base_scope);
            let env = TypeEnv::new(scope);
            let params = self.parameter_specs(&function.params, &env, None);
            let return_type = if function.return_type.is_none() {
                self.world
                    .body_returns
                    .get(&function.span)
                    .copied()
                    .unwrap_or(TypeId::UNKNOWN)
            } else {
                self.lower_return_type(function.return_type.as_ref(), function.is_async, &env, None)
            };
            let return_type = if function.is_generator && function.return_type.is_some() {
                self.generator_return_types
                    .get(&(info.module, function.span))
                    .copied()
                    .unwrap_or(return_type)
            } else {
                return_type
            };
            let generics = self.lower_generics(&function.type_params, &env);
            let callable_params = callable_params_from_specs(&function.params, &params);
            let (mut throws, _) = self.annotation_throws_and_params(
                &function.annotations,
                &env,
                function.is_async,
                &callable_params,
            );
            let (_, _) =
                self.annotation_injects_and_params(&function.annotations, &env, &callable_params);
            let mut with_row_vars = Vec::new();
            {
                let mut injects = Vec::new();
                crate::ty::lower::TypeLowerer::new(self.analysis, self.world).merge_with_effects(
                    &function.with_effects,
                    &env,
                    &mut throws,
                    &mut injects,
                    &mut with_row_vars,
                );
            }
            let forward = self.annotation_forward_params(&function.params, &callable_params);
            let mut throws_params = forward.clone();
            let mut inject_params = forward;
            if let Some(previous) = self.world.value_types.get(&symbol).copied() {
                let inferred_inject = crate::effects::callable_inject_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    Some(overload_index),
                );
                let inferred_throws = crate::effects::callable_throws_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    Some(overload_index),
                );
                crate::ty::arena::merge_param_indices(&mut inject_params, inferred_inject);
                crate::ty::arena::merge_param_indices(&mut throws_params, inferred_throws);
            }
            candidates.push(Candidate {
                kind: CallKind::Function {
                    symbol,
                    overload_index,
                },
                params,
                return_type,
                throws,
                owner_subst: HashMap::new(),
                throws_params,
                inject_params,
                with_row_vars,
                defer_row_errors: function.is_async || !function.with_effects.is_empty(),
                return_template: None,
                is_constructor: false,
                is_async: function.is_async,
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

    /// Builds the single callable signature used to validate macro invocation
    /// arguments. Macro calls are annotations rather than ordinary expression
    /// calls, so they deliberately do not participate in overload merging.
    pub(super) fn macro_candidates(&mut self, symbol: SymbolId) -> CalleeLookup {
        let info = self.analysis.symbols.symbol(symbol).clone();
        let Some(node) = info.decl_node else {
            return CalleeLookup::Unknown;
        };
        let Some(DeclRef::Macro(declaration)) = self.decls.get(&(info.module, node)).copied()
        else {
            return CalleeLookup::Unknown;
        };
        let base_scope = self.symbol_binding_scope(symbol);
        let scope = self.type_scope_for_params(&declaration.type_params, base_scope);
        let env = TypeEnv::new(scope);
        let params = self.parameter_specs(&declaration.params, &env, None);
        let return_type = self.lower_return_type(
            declaration.return_type.as_ref(),
            declaration.is_async,
            &env,
            None,
        );
        let generics = self.lower_generics(&declaration.type_params, &env);
        CalleeLookup::Candidates(vec![Candidate {
            kind: CallKind::Function {
                symbol,
                overload_index: 0,
            },
            params,
            return_type,
            throws: TypeId::NEVER,
            owner_subst: HashMap::new(),
            throws_params: Vec::new(),
            inject_params: Vec::new(),
            with_row_vars: Vec::new(),
            defer_row_errors: declaration.is_async,
            return_template: None,
            is_constructor: false,
            is_async: declaration.is_async,
            generics,
            declared_generics: declaration.type_params.len(),
        }])
    }

    pub(super) fn collect_method_candidates(
        &mut self,
        owner: SymbolId,
        owner_args: Vec<TypeId>,
        receiver_ty: TypeId,
        this_receiver: TypeId,
        name: &str,
        is_static: bool,
    ) -> Vec<Candidate> {
        let (root, root_args) = match self.arena().get(receiver_ty).clone() {
            Type::Nominal { symbol, args } => (symbol, args),
            Type::ConstructorOf(symbol) | Type::Namespace(symbol) => {
                (symbol, self.owner_args_for_receiver(receiver_ty, symbol))
            }
            _ => (owner, owner_args),
        };
        let mut candidates = Vec::new();
        // Callable-valued fields retain the ordinary member lookup path.
        if self
            .world
            .registry
            .member(owner, name)
            .is_none_or(|member| member.overloads.is_empty())
        {
            return candidates;
        }
        let mut methods = if self.world.registry.class(root).is_some() {
            let classes = self.class_chain_with_args(root, root_args);
            let mut methods = self.methods_in(&classes, name, is_static, receiver_ty);
            let ambient = self
                .analysis
                .modules
                .module(self.analysis.symbols.symbol(root).module)
                .is_declaration_file;
            if !is_static && !ambient {
                let interfaces = self.class_interfaces(&classes);
                let mut inherited = self.methods_in(&interfaces, name, false, receiver_ty);
                // Defaults provide implementations; an abstract declaration of
                // the same shape from another interface is only an obligation.
                inherited.sort_by_key(|method| method.sig.is_abstract);
                methods.extend(inherited);
            }
            methods
        } else {
            let interfaces = self.interface_closure_with_args(root, root_args);
            self.methods_in(&interfaces, name, is_static, receiver_ty)
        };
        methods = self.effective_methods(methods);
        for method in methods {
            let decl_owner = method.key.owner;
            let overload_index = method.key.overload_index;
            let Some(declaration) = self
                .method_declarations(decl_owner, name, is_static)
                .into_iter()
                .nth(overload_index)
            else {
                continue;
            };
            let owner_scope = self.symbol_type_scope(decl_owner);
            let owner_subst_nominal = self.nominal_subst(decl_owner, &method.owner_args);
            let scope = self.type_scope_for_params(&declaration.type_params, owner_scope);
            let mut env = TypeEnv::new(scope);
            env.subst = owner_subst_nominal.clone();
            let params = self.parameter_specs(&declaration.params, &env, Some(this_receiver));
            let mut return_type = self.lower_return_type(
                declaration.return_type.as_ref(),
                declaration.is_async,
                &env,
                Some(this_receiver),
            );
            if declaration.is_generator || declaration.return_type.is_none() {
                if let Some(inferred) = self.world.body_returns.get(&declaration.span).copied() {
                    return_type = self.substitute_type(inferred, &owner_subst_nominal);
                }
            }
            let generics = self.lower_generics(&declaration.type_params, &env);
            let callable_params = callable_params_from_specs(&declaration.params, &params);
            let (mut throws, _) = self.annotation_throws_and_params(
                &declaration.annotations,
                &env,
                declaration.is_async,
                &callable_params,
            );
            let (_, _) = self.annotation_injects_and_params(
                &declaration.annotations,
                &env,
                &callable_params,
            );
            let mut with_row_vars = Vec::new();
            {
                let mut injects = Vec::new();
                crate::ty::lower::TypeLowerer::new(self.analysis, self.world).merge_with_effects(
                    &declaration.with_effects,
                    &env,
                    &mut throws,
                    &mut injects,
                    &mut with_row_vars,
                );
            }
            let forward = self.annotation_forward_params(&declaration.params, &callable_params);
            let mut throws_params = forward.clone();
            let mut inject_params = forward;
            if let Some(previous) = self
                .world
                .registry
                .member(decl_owner, name)
                .and_then(|member| member.overloads.get(overload_index))
                .map(|signature| signature.ty)
            {
                let inferred_inject = crate::effects::callable_inject_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    None,
                );
                let inferred_throws = crate::effects::callable_throws_params_in(
                    &self.world.arena,
                    &self.world.registry,
                    previous,
                    None,
                );
                crate::ty::arena::merge_param_indices(&mut inject_params, inferred_inject);
                crate::ty::arena::merge_param_indices(&mut throws_params, inferred_throws);
            }
            let return_template = if declaration.is_generator || declaration.return_type.is_none() {
                None
            } else {
                Some(ReturnTemplate {
                    node: declaration.return_type.clone(),
                    scope,
                    subst: owner_subst_nominal.clone(),
                    is_async: declaration.is_async,
                    receiver: Some(this_receiver),
                })
            };
            candidates.push(Candidate {
                kind: CallKind::Method(method.key),
                params,
                return_type,
                throws,
                owner_subst: owner_subst_nominal,
                throws_params,
                inject_params,
                with_row_vars,
                defer_row_errors: declaration.is_async || !declaration.with_effects.is_empty(),
                return_template,
                is_constructor: false,
                is_async: declaration.is_async,
                generics,
                declared_generics: declaration.type_params.len(),
            });
        }
        candidates
    }

    pub(super) fn method_declarations(
        &self,
        owner: SymbolId,
        name: &str,
        is_static: bool,
    ) -> Vec<MethodDecl> {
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
                        annotations,
                        with_effects,
                        span,
                        ..
                    } = member
                    {
                        if *member_static == is_static && member_name.name == name {
                            declarations.push(MethodDecl {
                                annotations: annotations.clone(),
                                is_async: *is_async,
                                is_generator: *is_generator,
                                span: *span,
                                type_params: type_params.clone(),
                                params: params.clone(),
                                return_type: return_type.clone(),
                                with_effects: with_effects.clone(),
                            });
                        }
                    }
                }
            }
            Some(DeclRef::Interface(interface))
                if is_static
                    == interface.members.iter().any(|member| {
                        matches!(member, InterfaceMember::ConstructSignature { .. })
                    }) =>
            {
                for member in &interface.members {
                    if let InterfaceMember::Method {
                        name: member_name,
                        type_params,
                        params,
                        return_type,
                        annotations,
                        with_effects,
                        ..
                    } = member
                    {
                        if member_name.name == name {
                            declarations.push(MethodDecl {
                                annotations: annotations.clone(),
                                is_async: false,
                                is_generator: false,
                                span: member_name.span,
                                type_params: type_params.clone(),
                                params: params.clone(),
                                return_type: return_type.clone(),
                                with_effects: with_effects.clone(),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        declarations
    }
}
