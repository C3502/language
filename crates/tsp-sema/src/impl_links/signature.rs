//! Signature lowering, overload matching, and access-control compatibility.

use std::collections::HashMap;

use tsp_diagnostics::Span;
use tsp_syntax::ast::{AccessModifier, FunctionDeclaration, MacroDeclaration};

use crate::symbol::{SymbolId, SymbolKind};
use crate::ty::{
    is_assignable, is_equivalent, CallableType, MemberSig, Type, TypeEnv, TypeId, TypeLowerer,
    TypeWorld,
};
use crate::{NameAnalysis, ScopeId};

use super::collect::{target_functions, TopLevelDecl};
use super::Linker;

impl Linker<'_> {
    pub(super) fn check_function_link(
        &mut self,
        decl: &TopLevelDecl<'_>,
        function: &FunctionDeclaration,
        target_symbol: SymbolId,
        target_kind: SymbolKind,
    ) -> Option<Span> {
        if target_kind != SymbolKind::Function {
            self.kind_mismatch(decl, target_symbol, "function");
            return None;
        }
        let target_module = self.analysis.symbols.symbol(target_symbol).module;
        let target_ast = self.analysis.modules.module(target_module).ast.clone();
        let target_scope = self.analysis.module_scopes[&target_module];
        let source_scope = self.analysis.module_scopes[&decl.module];
        let source_sig =
            lower_function_signature(self.analysis, self.world, function, source_scope, false);
        let candidates = target_functions(self.analysis, &target_ast, target_symbol);
        let mut aliases = self.module_link_aliases(decl.module, target_module);
        aliases.insert(decl.symbol, target_symbol);
        for candidate in candidates {
            let key = (decl.module, decl.symbol, target_module, candidate.span);
            if self.used_targets.contains(&key) {
                continue;
            }
            let target_sig =
                lower_function_signature(self.analysis, self.world, candidate, target_scope, true);
            if function.is_generator != candidate.is_generator {
                continue;
            }
            if !callable_compatible(
                self.world,
                &source_sig,
                &target_sig,
                &HashMap::new(),
                &aliases,
            ) {
                continue;
            }
            self.used_targets.insert(key);
            return Some(
                candidate
                    .name
                    .as_ref()
                    .map_or(candidate.span, |name| name.span),
            );
        }
        let target_path = self.analysis.modules.module(target_module).path.clone();
        self.error(
            "E5007",
            format!(
                "declared function `{}` has no compatible implementation overload in `{target_path}`",
                decl.name
            ),
            decl.decl_span,
            "no matching implementation overload",
        );
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_member_overloads(
        &mut self,
        owner: &str,
        name: &str,
        source: &MemberSig,
        target: &MemberSig,
        subst: &HashMap<SymbolId, TypeId>,
        aliases: &HashMap<SymbolId, SymbolId>,
        span: Span,
    ) {
        let mut used = vec![false; target.overloads.len()];
        for source_overload in &source.overloads {
            let source_callable = self.world.arena.get(source_overload.ty).clone();
            let Type::Callable(source_callable) = source_callable else {
                continue;
            };
            let mut matched = false;
            for (index, target_overload) in target.overloads.iter().enumerate() {
                if used[index] {
                    continue;
                }
                if source_overload.is_generator != target_overload.is_generator {
                    continue;
                }
                if !access_covers(target_overload.access, source_overload.access) {
                    continue;
                }
                let Type::Callable(target_callable) =
                    self.world.arena.get(target_overload.ty).clone()
                else {
                    continue;
                };
                if callable_compatible(
                    self.world,
                    &source_callable,
                    &target_callable,
                    subst,
                    aliases,
                ) {
                    used[index] = true;
                    matched = true;
                    break;
                }
            }
            if !matched {
                self.error(
                    "E5012",
                    format!(
                        "method `{name}` of `{owner}` has no compatible implementation overload"
                    ),
                    span,
                    "incompatible method signature",
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_constructors(
        &mut self,
        source: &[CallableType],
        source_access: &[AccessModifier],
        target: &[CallableType],
        target_access: &[AccessModifier],
        subst: &HashMap<SymbolId, TypeId>,
        aliases: &HashMap<SymbolId, SymbolId>,
        owner: &str,
        span: Span,
    ) {
        let mut used = vec![false; target.len()];
        for (index, source_constructor) in source.iter().enumerate() {
            let wanted_access = source_access
                .get(index)
                .copied()
                .unwrap_or(AccessModifier::Public);
            let mut matched = false;
            for (target_index, target_constructor) in target.iter().enumerate() {
                if used[target_index] {
                    continue;
                }
                let found_access = target_access
                    .get(target_index)
                    .copied()
                    .unwrap_or(AccessModifier::Public);
                if access_covers(found_access, wanted_access)
                    && callable_compatible(
                        self.world,
                        source_constructor,
                        target_constructor,
                        subst,
                        aliases,
                    )
                {
                    used[target_index] = true;
                    matched = true;
                    break;
                }
            }
            if !matched {
                self.error(
                    "E5012",
                    format!("class `{owner}` has no compatible implementation constructor"),
                    span,
                    "incompatible constructor",
                );
            }
        }
    }
}

// ----------------------------------------------------------------------
// Signature lowering and comparison
// ----------------------------------------------------------------------

fn lower_function_signature(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    function: &FunctionDeclaration,
    module_scope: ScopeId,
    use_inferred_return: bool,
) -> CallableType {
    let inferred = if use_inferred_return {
        world.body_returns.get(&function.span).copied()
    } else {
        None
    };
    let mut lowerer = TypeLowerer::new(analysis, world);
    let scope = lowerer.type_scope_for_params(&function.type_params, module_scope);
    let env = TypeEnv::new(scope);
    let type_params = lowerer.record_type_params(&function.type_params, &env);
    let params = lowerer.lower_params(&function.params, &env);
    let return_type = inferred.unwrap_or_else(|| {
        function
            .return_type
            .as_ref()
            .map_or(TypeId::UNKNOWN, |ty| lowerer.lower(ty, &env))
    });
    let mut throws = TypeId::NEVER;
    let mut injects = Vec::new();
    let mut with_row_vars = Vec::new();
    lowerer.merge_with_effects(
        &function.with_effects,
        &env,
        &mut throws,
        &mut injects,
        &mut with_row_vars,
    );
    CallableType {
        is_constructor: false,
        is_async: function.is_async,
        type_params,
        params,
        return_type,
        throws,
        injects,
        throws_params: Vec::new(),
        inject_params: Vec::new(),
        with_row_vars,
    }
}

pub(super) fn lower_macro_signature(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    macro_declaration: &MacroDeclaration,
    module_scope: ScopeId,
) -> CallableType {
    let mut lowerer = TypeLowerer::new(analysis, world);
    let scope = lowerer.type_scope_for_params(&macro_declaration.type_params, module_scope);
    let env = TypeEnv::new(scope);
    let type_params = lowerer.record_type_params(&macro_declaration.type_params, &env);
    let params = lowerer.lower_params(&macro_declaration.params, &env);
    let return_type = macro_declaration
        .return_type
        .as_ref()
        .map_or(TypeId::UNKNOWN, |ty| lowerer.lower(ty, &env));
    CallableType {
        is_constructor: false,
        is_async: macro_declaration.is_async,
        type_params,
        params,
        return_type,
        throws: TypeId::NEVER,
        injects: Vec::new(),
        throws_params: Vec::new(),
        inject_params: Vec::new(),
        with_row_vars: Vec::new(),
    }
}

pub(super) fn callable_compatible(
    world: &mut TypeWorld,
    source: &CallableType,
    target: &CallableType,
    outer: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> bool {
    if source.type_params.len() != target.type_params.len()
        || source.params.len() != target.params.len()
        || !crate::ty::subtype::async_callable_compatible(&world.arena, source, target)
        || source.is_constructor != target.is_constructor
    {
        return false;
    }
    let mut subst = outer.clone();
    for (from, to) in source.type_params.iter().zip(&target.type_params) {
        let name = world
            .type_param_info(*to)
            .map_or_else(String::new, |info| info.name.clone());
        let ty = world.arena.intern(Type::TypeParam { symbol: *to, name });
        subst.insert(*from, ty);
    }
    for (from, to) in source.type_params.iter().zip(&target.type_params) {
        let source_constraint = world
            .type_param_info(*from)
            .and_then(|info| info.constraint);
        let target_constraint = world.type_param_info(*to).and_then(|info| info.constraint);
        let compatible = match (source_constraint, target_constraint) {
            (None, None) => true,
            (Some(left), Some(right)) => {
                types_compatible_subst(world, left, right, &subst, aliases)
            }
            (Some(left), None) => is_wildcard(world, left),
            (None, Some(right)) => is_wildcard(world, right),
        };
        if !compatible {
            return false;
        }
    }
    for (source_param, target_param) in source.params.iter().zip(&target.params) {
        if source_param.is_optional != target_param.is_optional
            || source_param.is_rest != target_param.is_rest
        {
            return false;
        }
        if !types_compatible_subst(world, source_param.ty, target_param.ty, &subst, aliases) {
            return false;
        }
    }
    types_compatible_subst(
        world,
        source.return_type,
        target.return_type,
        &subst,
        aliases,
    )
}

pub(super) fn type_param_subst(
    world: &mut TypeWorld,
    source: &[crate::ty::TypeParamInfo],
    target: &[crate::ty::TypeParamInfo],
) -> HashMap<SymbolId, TypeId> {
    let mut subst = HashMap::new();
    for (source, target) in source.iter().zip(target) {
        let ty = world.arena.intern(Type::TypeParam {
            symbol: target.symbol,
            name: target.name.clone(),
        });
        subst.insert(source.symbol, ty);
    }
    subst
}

pub(super) fn types_compatible_subst(
    world: &mut TypeWorld,
    source: TypeId,
    target: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> bool {
    if is_wildcard(world, source) || is_wildcard(world, target) {
        return true;
    }
    let source = normalize_link_type(&mut world.arena, source, subst, aliases, 0);
    types_compatible(world, source, target)
}

fn normalize_link_type(
    arena: &mut crate::ty::TypeArena,
    ty: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
    depth: u32,
) -> TypeId {
    const MAX_DEPTH: u32 = 64;
    if depth >= MAX_DEPTH {
        return TypeId::UNKNOWN;
    }
    let next = depth + 1;
    match arena.get(ty).clone() {
        Type::TypeParam { symbol, .. } => subst.get(&symbol).map_or(ty, |mapped| {
            normalize_link_type(arena, *mapped, subst, aliases, next)
        }),
        Type::Nominal { symbol, args } => {
            let symbol = aliases.get(&symbol).copied().unwrap_or(symbol);
            let args = args
                .into_iter()
                .map(|arg| normalize_link_type(arena, arg, subst, aliases, next))
                .collect();
            arena.nominal(symbol, args)
        }
        Type::Tuple {
            is_readonly,
            elements,
        } => {
            let elements = elements
                .into_iter()
                .map(|element| crate::ty::TupleElementType {
                    ty: normalize_link_type(arena, element.ty, subst, aliases, next),
                    ..element
                })
                .collect();
            arena.intern(Type::Tuple {
                is_readonly,
                elements,
            })
        }
        Type::Union(members) => {
            let members = members
                .into_iter()
                .map(|member| normalize_link_type(arena, member, subst, aliases, next))
                .collect::<Vec<_>>();
            arena.union(&members)
        }
        Type::Intersection(members) => {
            let members = members
                .into_iter()
                .map(|member| normalize_link_type(arena, member, subst, aliases, next))
                .collect::<Vec<_>>();
            arena.intersection(&members)
        }
        Type::Callable(callable) => {
            let params = callable
                .params
                .into_iter()
                .map(|param| crate::ty::CallableParam {
                    ty: normalize_link_type(arena, param.ty, subst, aliases, next),
                    ..param
                })
                .collect();
            let return_type =
                normalize_link_type(arena, callable.return_type, subst, aliases, next);
            let throws = normalize_link_type(arena, callable.throws, subst, aliases, next);
            let injects = callable
                .injects
                .into_iter()
                .map(|mut key| {
                    key.ty = normalize_link_type(arena, key.ty, subst, aliases, next);
                    key
                })
                .collect();
            arena.intern(Type::Callable(CallableType {
                params,
                return_type,
                throws,
                injects,
                with_row_vars: normalize_link_row_vars(
                    arena,
                    callable.with_row_vars,
                    subst,
                    aliases,
                ),
                ..callable
            }))
        }
        Type::OverloadSet(signatures) => {
            let signatures = signatures
                .into_iter()
                .map(|signature| normalize_link_type(arena, signature, subst, aliases, next))
                .collect();
            arena.intern(Type::OverloadSet(signatures))
        }
        Type::EffectRow(row) => {
            let throws = normalize_link_type(arena, row.throws, subst, aliases, next);
            let injects = row
                .injects
                .into_iter()
                .map(|mut key| {
                    key.ty = normalize_link_type(arena, key.ty, subst, aliases, next);
                    key
                })
                .collect::<Vec<_>>();
            let mut row = crate::ty::arena::EffectRow {
                throws,
                injects,
                row_vars: normalize_link_row_vars(arena, row.row_vars, subst, aliases),
            };
            row.normalize();
            arena.intern(Type::EffectRow(row))
        }
        Type::ConstructorOf(symbol) => {
            let symbol = aliases.get(&symbol).copied().unwrap_or(symbol);
            arena.intern(Type::ConstructorOf(symbol))
        }
        Type::Namespace(symbol) => {
            let symbol = aliases.get(&symbol).copied().unwrap_or(symbol);
            arena.intern(Type::Namespace(symbol))
        }
        _ => ty,
    }
}

/// Rewrites effect-row parameter symbols across an implementation-link
/// boundary: substituted type parameters map to the target parameter symbol,
/// and declaration-side nominal symbols map through the module aliases.
fn normalize_link_row_vars(
    arena: &crate::ty::TypeArena,
    vars: Vec<SymbolId>,
    subst: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> Vec<SymbolId> {
    let mut out = Vec::with_capacity(vars.len());
    for var in vars {
        let mapped = match subst.get(&var).map(|ty| arena.get(*ty)) {
            Some(Type::TypeParam { symbol, .. }) => *symbol,
            _ => aliases.get(&var).copied().unwrap_or(var),
        };
        out.push(mapped);
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn types_compatible(world: &TypeWorld, left: TypeId, right: TypeId) -> bool {
    if is_wildcard(world, left) || is_wildcard(world, right) {
        return true;
    }
    is_equivalent(&world.arena, left, right)
        // Function-signature interfaces and structural callables are two
        // spellings of the same contract. `is_equivalent` only compares the
        // arena node tags, so also accept mutual assignability when a
        // declared nominal interface matches an inferred callable (or the
        // reverse) at a link boundary.
        || (is_callable_contract(world, left)
            && is_callable_contract(world, right)
            && is_assignable(world, left, right)
            && is_assignable(world, right, left))
}

fn is_callable_contract(world: &TypeWorld, ty: TypeId) -> bool {
    match world.arena.get(ty) {
        Type::Callable(_) => true,
        Type::OverloadSet(signatures) => {
            !signatures.is_empty()
                && signatures
                    .iter()
                    .all(|signature| matches!(world.arena.get(*signature), Type::Callable(_)))
        }
        Type::Nominal { symbol, .. } => world
            .registry
            .call_signatures(*symbol)
            .is_some_and(|signatures| !signatures.is_empty()),
        _ => false,
    }
}

/// Assignability across an implementation-link boundary: declaration-side
/// nominal symbols are first rewritten through `aliases` to their
/// implementation-side counterparts. When the contract is a function-signature
/// interface and the implementation value has a structural callable type (or
/// the reverse), both sides are expanded to call sheets and compared
/// structurally with the same aliases.
pub(super) fn types_assignable_with_aliases(
    world: &mut TypeWorld,
    source: TypeId,
    target: TypeId,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> bool {
    if is_wildcard(world, source) || is_wildcard(world, target) {
        return true;
    }
    let empty = HashMap::new();
    let source = normalize_link_type(&mut world.arena, source, &empty, aliases, 0);
    let target = normalize_link_type(&mut world.arena, target, &empty, aliases, 0);
    if is_assignable(world, source, target) {
        return true;
    }
    let Some(source_sigs) = link_callable_signatures(world, source, &empty, aliases) else {
        return false;
    };
    let Some(target_sigs) = link_callable_signatures(world, target, &empty, aliases) else {
        return false;
    };
    !target_sigs.is_empty()
        && !source_sigs.is_empty()
        && target_sigs.iter().all(|target_sig| {
            source_sigs.iter().any(|source_sig| {
                callable_compatible(world, source_sig, target_sig, &empty, aliases)
            })
        })
}

/// Expands a link-boundary type into structurally comparable callable
/// signatures. Function-signature interfaces (and their generic arguments)
/// are flattened into normalized call sheets.
fn link_callable_signatures(
    world: &mut TypeWorld,
    ty: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> Option<Vec<CallableType>> {
    match world.arena.get(ty).clone() {
        Type::Callable(callable) => Some(vec![normalize_callable(world, callable, subst, aliases)]),
        Type::OverloadSet(signatures) => {
            let mut callables = Vec::with_capacity(signatures.len());
            for signature in signatures {
                let Type::Callable(callable) = world.arena.get(signature).clone() else {
                    return None;
                };
                callables.push(normalize_callable(world, callable, subst, aliases));
            }
            Some(callables)
        }
        Type::Nominal { symbol, args } => {
            let signatures = world.registry.call_signatures(symbol)?.to_vec();
            let mut frame = subst.clone();
            if let Some(params) = world.registry.type_params(symbol) {
                for (param, arg) in params.iter().zip(args) {
                    frame.insert(param.symbol, arg);
                }
            }
            Some(
                signatures
                    .into_iter()
                    .map(|callable| normalize_callable(world, callable, &frame, aliases))
                    .collect(),
            )
        }
        _ => None,
    }
}

fn normalize_callable(
    world: &mut TypeWorld,
    callable: CallableType,
    subst: &HashMap<SymbolId, TypeId>,
    aliases: &HashMap<SymbolId, SymbolId>,
) -> CallableType {
    let params = callable
        .params
        .into_iter()
        .map(|param| crate::ty::CallableParam {
            ty: normalize_link_type(&mut world.arena, param.ty, subst, aliases, 0),
            ..param
        })
        .collect();
    let return_type =
        normalize_link_type(&mut world.arena, callable.return_type, subst, aliases, 0);
    let throws = normalize_link_type(&mut world.arena, callable.throws, subst, aliases, 0);
    let injects = callable
        .injects
        .into_iter()
        .map(|mut key| {
            key.ty = normalize_link_type(&mut world.arena, key.ty, subst, aliases, 0);
            key
        })
        .collect();
    CallableType {
        params,
        return_type,
        throws,
        injects,
        ..callable
    }
}

pub(super) fn is_wildcard(world: &TypeWorld, ty: TypeId) -> bool {
    matches!(world.arena.get(ty), Type::Unknown | Type::Error)
}

pub(super) fn access_covers(found: AccessModifier, wanted: AccessModifier) -> bool {
    match wanted {
        AccessModifier::Public => found == AccessModifier::Public,
        AccessModifier::Protected => found != AccessModifier::Private,
        AccessModifier::Private => true,
    }
}
