//! Reference, alias, type-block, constructor, and pattern lowering.

use std::collections::HashSet;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{TypeKind, TypeNode, TypeParameter, TypeReference};

use super::{DeclRef, InferInfo, TypeEnv, TypeLowerer};
use crate::ty::arena::{CapabilityKey, EffectRow, Type, TypeId};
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
                if !self.allow_effect_row_param
                    && self
                        .world
                        .type_param_info(symbol)
                        .is_some_and(|info| info.is_effect_row)
                {
                    return self.fail(
                        "E4042",
                        format!(
                            "effect-row parameter `{display}` cannot be used as an ordinary data type"
                        ),
                        reference.span,
                    );
                }
                self.world.arena.intern(Type::TypeParam { symbol, name })
            }
            SymbolKind::TypeParameter => self.fail(
                "E2102",
                format!("type parameter `{display}` does not take type arguments"),
                reference.span,
            ),
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Effect | SymbolKind::Enum => {
                self.nominal_with_args(symbol, &args, &reference.effect_args, env, reference.span)
            }
            SymbolKind::EnumMember => match self.enum_of_member(symbol) {
                Some(s) => {
                    self.nominal_with_args(s, &args, &reference.effect_args, env, reference.span)
                }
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
    fn nominal_with_args(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        effect_nodes: &[TypeNode],
        env: &TypeEnv,
        span: Span,
    ) -> TypeId {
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
        let data_params: Vec<_> = params
            .iter()
            .filter(|param| !param.is_effect_row)
            .cloned()
            .collect();
        let effect_params: Vec<_> = params
            .iter()
            .filter(|param| param.is_effect_row)
            .cloned()
            .collect();
        if args.len() > data_params.len() {
            return self.fail(
                "E2102",
                format!(
                    "type `{name}` expects at most {} type argument(s), found {}",
                    data_params.len(),
                    args.len()
                ),
                span,
            );
        }
        if effect_nodes.is_empty() && effect_params.is_empty() {
            // Ordinary nominal type.
        }
        if effect_params.is_empty() && !effect_nodes.is_empty() {
            return self.fail(
                "E2102",
                format!("type `{name}` does not accept `with` effect-row arguments"),
                span,
            );
        }
        let mut data_resolved = args.to_vec();
        while data_resolved.len() < data_params.len() {
            let param = &data_params[data_resolved.len()];
            if let Some(default) = param.default {
                let subst = self.nominal_subst(symbol, &data_resolved);
                data_resolved.push(substitute(&mut self.world.arena, default, &subst));
            } else if param.has_default {
                data_resolved.push(TypeId::UNKNOWN);
            } else {
                return self.fail(
                    "E2102",
                    format!("type `{name}` is missing type argument `{}`", param.name),
                    span,
                );
            }
        }
        let mut effect_resolved = Vec::with_capacity(effect_params.len());
        if effect_params.len() == 1 {
            let row = if effect_nodes.is_empty() {
                EffectRow::EMPTY
            } else {
                self.lower_effect_row_items(effect_nodes, env)
            };
            effect_resolved.push(self.world.arena.effect_row(row));
        } else if effect_params.len() > 1 {
            if effect_nodes.len() > effect_params.len() {
                return self.fail(
                    "E2102",
                    format!(
                        "type `{name}` expects at most {} effect-row argument(s), found {}",
                        effect_params.len(),
                        effect_nodes.len()
                    ),
                    span,
                );
            }
            for index in 0..effect_params.len() {
                let row = match effect_nodes.get(index) {
                    Some(node) => self.lower_effect_row_items(std::slice::from_ref(node), env),
                    None => EffectRow::EMPTY,
                };
                effect_resolved.push(self.world.arena.effect_row(row));
            }
        }
        let mut resolved = data_resolved;
        resolved.extend(effect_resolved);
        self.world.arena.nominal(symbol, resolved)
    }

    /// Classifies every item of one `with` effect row and merges them.
    pub(crate) fn lower_effect_row_items(
        &mut self,
        items: &[TypeNode],
        env: &TypeEnv,
    ) -> EffectRow {
        let mut row = EffectRow::EMPTY;
        for item in items {
            let part = self.classify_effect_item(item, env);
            self.world.arena.merge_effect_row(&mut row, &part);
        }
        row
    }

    /// Classifies one item in a `with` effect row into a row variable, a
    /// thrown error type, or a capability/effect key.
    fn classify_effect_item(&mut self, item: &TypeNode, env: &TypeEnv) -> EffectRow {
        let saved = self.allow_effect_row_param;
        self.allow_effect_row_param = true;
        let ty = self.lower(item, env);
        self.allow_effect_row_param = saved;
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN {
            return EffectRow::EMPTY;
        }
        if let Type::EffectRow(row) = self.world.arena.get(ty).clone() {
            return row;
        }
        if let Type::TypeParam { symbol, .. } = self.world.arena.get(ty).clone() {
            if self
                .world
                .type_param_info(symbol)
                .is_some_and(|info| info.is_effect_row)
            {
                return EffectRow {
                    throws: TypeId::NEVER,
                    injects: Vec::new(),
                    row_vars: vec![symbol],
                };
            }
        }
        if let Some(error_symbol) = self.world.well_known().error {
            let error_ty = self.world.arena.nominal(error_symbol, Vec::new());
            if crate::ty::is_assignable(self.world, ty, error_ty) {
                return EffectRow {
                    throws: ty,
                    injects: Vec::new(),
                    row_vars: Vec::new(),
                };
            }
        }
        if let Type::Nominal { symbol, .. } = self.world.arena.get(ty) {
            let symbol = *symbol;
            if self.is_builtin_value_type(symbol) {
                self.error(
                    "E4042",
                    "`with` effect row items must be effect-row parameters, effect or capability types, or error types",
                    item.span,
                );
                return EffectRow::EMPTY;
            }
            if self.world.registry.is_effect(symbol)
                || self.world.registry.interface(symbol).is_some()
                || self.world.registry.class(symbol).is_some()
            {
                return EffectRow {
                    throws: TypeId::NEVER,
                    injects: vec![CapabilityKey::new(ty, None)],
                    row_vars: Vec::new(),
                };
            }
        }
        self.error(
            "E4042",
            "`with` effect row items must be effect-row parameters, effect or capability types, or error types",
            item.span,
        );
        EffectRow::EMPTY
    }

    /// Whether `symbol` names a compiler-managed built-in value type (numbers,
    /// `String`, arrays, maps, `Promise`, ...) that can never act as a
    /// capability or algebraic effect in a `with` row.
    fn is_builtin_value_type(&self, symbol: SymbolId) -> bool {
        let well_known = self.world.well_known();
        let builtin = [
            well_known.int,
            well_known.int8,
            well_known.int16,
            well_known.int32,
            well_known.uint8,
            well_known.uint16,
            well_known.uint32,
            well_known.uint64,
            well_known.float,
            well_known.float32,
            well_known.string,
            well_known.boolean,
            well_known.object,
            well_known.regexp,
            well_known.array,
            well_known.readonly_array,
            well_known.map,
            well_known.readonly_map,
            well_known.set,
            well_known.readonly_set,
            well_known.promise,
            well_known.catch_context,
            well_known.instance_type,
            well_known.constructor_parameters,
        ];
        builtin.contains(&Some(symbol))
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
