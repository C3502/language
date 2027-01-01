//! Reference, alias, type-block, constructor, and pattern lowering.

use std::collections::HashSet;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{TypeKind, TypeNode, TypeParameter, TypeReference};

use super::{DeclRef, InferInfo, TypeEnv, TypeLowerer};
use crate::ty::arena::{Type, TypeId};
use crate::ty::PendingBound;
use crate::{ScopeId, SymbolId, SymbolKind};

use super::qualified;
use super::substitution::{collect_infer_nodes, substitute};

impl<'a> TypeLowerer<'a> {
    pub(super) fn lower_reference_inner(
        &mut self,
        reference: &TypeReference,
        node: Option<&TypeNode>,
        env: &TypeEnv,
    ) -> TypeId {
        if reference.name.parts.len() == 1 {
            let name = &reference.name.parts[0].name;
            if let Some(&ty) = env.locals.get(name) {
                return if reference.type_args.is_empty() {
                    ty
                } else {
                    self.fail(
                        "E2102",
                        format!("local type alias `{name}` does not take type arguments"),
                        reference.span,
                    )
                };
            }
        }
        let symbol = node
            .and_then(|n| {
                self.world
                    .module_for_source(n.span.source)
                    .and_then(|module| self.analysis.type_refs.get(&(module, n.id)).copied())
            })
            .or_else(|| self.lookup_type_reference(reference, env.scope));
        let Some(symbol) = symbol else {
            return self.fail(
                "E2103",
                format!("cannot find type `{}`", qualified(&reference.name)),
                reference.span,
            );
        };
        if let Some(&bound) = env.subst.get(&symbol) {
            return bound;
        }
        let args: Vec<_> = reference
            .type_args
            .iter()
            .map(|arg| self.lower(arg, env))
            .collect();
        let display = qualified(&reference.name);
        match self.analysis.symbols.symbol(symbol).kind {
            SymbolKind::TypeParameter if args.is_empty() => {
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                self.world.arena.intern(Type::TypeParam { symbol, name })
            }
            SymbolKind::TypeParameter => self.fail(
                "E2102",
                format!("type parameter `{display}` does not take type arguments"),
                reference.span,
            ),
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Effect | SymbolKind::Enum => {
                self.nominal_with_args(symbol, &args, reference.span)
            }
            SymbolKind::EnumMember => match self.enum_of_member(symbol) {
                Some(s) => self.nominal_with_args(s, &args, reference.span),
                None => self.fail(
                    "E2103",
                    format!("cannot resolve enum member `{display}`"),
                    reference.span,
                ),
            },
            SymbolKind::TypeAlias if self.world.well_known().instance_type == Some(symbol) => {
                self.lower_constructor_utility(&args, reference.span, "InstanceType")
            }
            SymbolKind::TypeAlias
                if self.world.well_known().constructor_parameters == Some(symbol) =>
            {
                self.lower_constructor_utility(&args, reference.span, "ConstructorParameters")
            }
            SymbolKind::TypeAlias => self.expand_alias(symbol, &args, reference.span),
            SymbolKind::TypeBlock => self.instantiate_block(symbol, &args, reference.span),
            _ => self.fail(
                "E2103",
                format!("`{display}` cannot be used as a type"),
                reference.span,
            ),
        }
    }
    fn enum_of_member(&self, member: SymbolId) -> Option<SymbolId> {
        let symbols = &self.analysis.symbols;
        symbols.iter_symbols().find_map(|symbol| {
            if symbol.kind != SymbolKind::Enum {
                return None;
            }
            let scope = symbols.scope(symbol.namespace_scope?);
            (scope.value_bindings.values().any(|id| *id == member)
                || scope.type_bindings.values().any(|id| *id == member))
            .then_some(symbol.id)
        })
    }
    fn lookup_type_reference(&self, reference: &TypeReference, scope: ScopeId) -> Option<SymbolId> {
        let symbols = &self.analysis.symbols;
        let mut parts = reference.name.parts.iter();
        let mut symbol = symbols.lookup_type(scope, &parts.next()?.name)?;
        let mut seen = HashSet::from([symbol]);
        for part in parts {
            symbol = symbols.lookup_member_in_namespace(symbol, &part.name)?;
            if !seen.insert(symbol) {
                return None;
            }
        }
        Some(symbol)
    }
    fn nominal_with_args(&mut self, symbol: SymbolId, args: &[TypeId], span: Span) -> TypeId {
        let needs_fill = self
            .world
            .registry
            .type_params(symbol)
            .is_some_and(|ps| ps.iter().any(|p| p.has_default && p.default.is_none()))
            && !self.world.type_params_in_progress.contains(&symbol);
        if needs_fill {
            self.fill_nominal_type_params(symbol);
        }
        let params = self
            .world
            .registry
            .type_params(symbol)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if args.len() > params.len() {
            return self.fail(
                "E2102",
                format!(
                    "type `{name}` expects at most {} type argument(s), found {}",
                    params.len(),
                    args.len()
                ),
                span,
            );
        }
        let mut resolved = args.to_vec();
        while resolved.len() < params.len() {
            let param = &params[resolved.len()];
            if let Some(default) = param.default {
                let subst = self.nominal_subst(symbol, &resolved);
                resolved.push(substitute(&mut self.world.arena, default, &subst));
            } else if param.has_default {
                resolved.push(TypeId::UNKNOWN);
            } else {
                return self.fail(
                    "E2102",
                    format!("type `{name}` is missing type argument `{}`", param.name),
                    span,
                );
            }
        }
        self.world.arena.nominal(symbol, resolved)
    }
    fn bind_type_params(
        &mut self,
        params: &[TypeParameter],
        args: &[TypeId],
        scope: ScopeId,
        owner: SymbolId,
        span: Span,
    ) -> Option<TypeEnv> {
        let mut env = TypeEnv::new(scope);
        let name = self.analysis.symbols.symbol(owner).name.clone();
        if args.len() > params.len() {
            self.error(
                "E2102",
                format!(
                    "type `{name}` expects at most {} type argument(s), found {}",
                    params.len(),
                    args.len()
                ),
                span,
            );
            return None;
        }
        for (index, param) in params.iter().enumerate() {
            if param.name.name.is_empty() {
                continue;
            }
            let Some(symbol) = self.world.span_symbols.get(&param.name.span).copied() else {
                continue;
            };
            let value = if let Some(arg) = args.get(index) {
                *arg
            } else if let Some(d) = &param.default {
                self.lower(d, &env)
            } else {
                self.error(
                    "E2102",
                    format!(
                        "type `{name}` is missing type argument `{}`",
                        param.name.name
                    ),
                    span,
                );
                return None;
            };
            env.subst.insert(symbol, value);
        }
        Some(env)
    }
    pub(crate) fn expand_alias(&mut self, symbol: SymbolId, args: &[TypeId], span: Span) -> TypeId {
        let key = (symbol, args.to_vec());
        if let Some(&cached) = self.world.alias_cache.get(&key) {
            return cached;
        }
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if self
            .active
            .iter()
            .any(|(id, active)| *id == symbol && active == args)
        {
            return self.fail(
                "E2104",
                format!("recursive type alias expansion involving `{name}`"),
                span,
            );
        }
        let Some(DeclRef::Alias(alias)) = self.decl_ref(symbol) else {
            return self.fail(
                "E2103",
                format!("cannot find declaration of type alias `{name}`"),
                span,
            );
        };
        let scope = self.type_scope_for_params(&alias.type_params, self.world.decl_scope(symbol));
        let Some(env) = self.bind_type_params(&alias.type_params, args, scope, symbol, span) else {
            return TypeId::ERROR;
        };
        self.active.push((symbol, args.to_vec()));
        let result = self.lower(&alias.ty, &env);
        self.active.pop();
        if result != TypeId::ERROR {
            self.world.alias_cache.insert(key, result);
        }
        result
    }
    pub(super) fn instantiate_block(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        span: Span,
    ) -> TypeId {
        let key = (symbol, args.to_vec());
        if let Some(&cached) = self.world.block_cache.get(&key) {
            return cached;
        }
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if self
            .active
            .iter()
            .any(|(id, active)| *id == symbol && active == args)
        {
            return self.fail(
                "E2104",
                format!("recursive type computation involving `{name}`"),
                span,
            );
        }
        let Some(DeclRef::Block(declaration)) = self.decl_ref(symbol) else {
            return self.fail(
                "E2103",
                format!("cannot find declaration of type `{name}`"),
                span,
            );
        };
        let scope =
            self.type_scope_for_params(&declaration.type_params, self.world.decl_scope(symbol));
        let Some(env) = self.bind_type_params(&declaration.type_params, args, scope, symbol, span)
        else {
            return TypeId::ERROR;
        };
        self.active.push((symbol, args.to_vec()));
        let bound = declaration.ty.as_ref().map(|b| self.lower(b, &env));
        let result = self.execute_type_block(&declaration.block, &env);
        self.active.pop();
        if let Some(bound) = bound {
            if result != TypeId::ERROR {
                self.world.pending_bounds.push(PendingBound {
                    symbol,
                    result,
                    bound,
                    span,
                });
            }
        }
        if result != TypeId::ERROR {
            self.world.block_cache.insert(key, result);
        }
        result
    }
    fn lower_constructor_utility(&mut self, args: &[TypeId], span: Span, name: &str) -> TypeId {
        if args.len() != 1 {
            return self.fail(
                "E2102",
                format!("`{name}` expects 1 type argument, found {}", args.len()),
                span,
            );
        }
        if args[0] == TypeId::ERROR {
            return TypeId::ERROR;
        }
        if let Some(s) = self.signatures_of(args[0], true).first().cloned() {
            return if name == "ConstructorParameters" {
                self.tuple_from_params(&s.params)
            } else {
                s.return_type
            };
        }
        self.fail(
            "E2102",
            format!("`{name}` requires a constructor type"),
            span,
        )
    }

    /// Narrows the union member variable referenced by a conditional `check`.
    pub(crate) fn narrow_env(&self, node: &TypeNode, env: &TypeEnv, member: TypeId) -> TypeEnv {
        let mut current = node;
        while let TypeKind::Paren(inner) = &current.kind {
            current = inner;
        }
        let TypeKind::Reference(reference) = &current.kind else {
            return env.clone();
        };
        if reference.name.parts.len() != 1 || !reference.type_args.is_empty() {
            return env.clone();
        }
        let name = &reference.name.parts[0].name;
        let mut narrowed = env.clone();
        if env.locals.contains_key(name) {
            narrowed.locals.insert(name.clone(), member);
            return narrowed;
        }
        let symbol = self
            .world
            .module_for_source(current.span.source)
            .and_then(|module| self.analysis.type_refs.get(&(module, current.id)).copied())
            .or_else(|| self.analysis.symbols.lookup_type(env.scope, name));
        if symbol.is_some_and(|s| env.subst.contains_key(&s)) {
            narrowed.locals.insert(name.clone(), member);
        }
        narrowed
    }
    /// Lowers a pattern, collecting unique `infer` binders and constraints.
    pub(crate) fn lower_pattern(
        &mut self,
        pattern: &TypeNode,
        env: &TypeEnv,
    ) -> (TypeId, Vec<InferInfo>) {
        let mut nodes = Vec::new();
        collect_infer_nodes(pattern, &mut nodes);
        let mut entries: Vec<(SymbolId, String, Vec<&TypeNode>)> = Vec::new();
        for node in nodes {
            let TypeKind::Infer { name, constraint } = &node.kind else {
                continue;
            };
            let symbol = self
                .world
                .span_symbols
                .get(&name.span)
                .copied()
                .or_else(|| {
                    self.world
                        .module_for_source(node.span.source)
                        .and_then(|module| self.analysis.type_refs.get(&(module, node.id)).copied())
                });
            let Some(symbol) = symbol else {
                continue;
            };
            let Some(entry) = entries.iter_mut().find(|(id, _, _)| *id == symbol) else {
                entries.push((
                    symbol,
                    name.name.clone(),
                    constraint.as_deref().into_iter().collect(),
                ));
                continue;
            };
            if let Some(constraint) = constraint.as_deref() {
                entry.2.push(constraint);
            }
        }
        let mut pattern_env = env.clone();
        for (symbol, name, _) in &entries {
            let placeholder = self.world.arena.intern(Type::TypeParam {
                symbol: *symbol,
                name: name.clone(),
            });
            pattern_env.locals.insert(name.clone(), placeholder);
        }
        let infers = entries
            .into_iter()
            .map(|(symbol, name, constraints)| {
                let constraint = constraints.into_iter().fold(None, |acc, node| {
                    let lowered = self.lower(node, &pattern_env);
                    Some(match acc {
                        Some(p) => self.world.arena.intersection(&[p, lowered]),
                        None => lowered,
                    })
                });
                InferInfo {
                    symbol,
                    name,
                    constraint,
                }
            })
            .collect();
        (self.lower(pattern, &pattern_env), infers)
    }
    /// Returns the element type of `Array<T>` / `ReadonlyArray<T>`, else `ty`.
    pub(crate) fn rest_element(&self, ty: TypeId) -> TypeId {
        self.world.arena.array_element(ty).unwrap_or(ty)
    }
}
