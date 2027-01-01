//! Throws contract validation between `.d.tsp` declaration links and their
//! implementations.

use std::collections::HashMap;

use tsp_diagnostics::{DiagnosticBag, Span};

use crate::check::TypeCheckResult;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

use super::calls::arena_callable;
use super::infer::{callable_throws_at, union_errors};

/// Maps declaration-file type symbols to the same-named symbols of their
/// linked implementation module. Mirrors `impl_links::verify` so throws types
/// that spell `ParseError` on both sides compare as the same nominal type.
fn link_type_aliases(
    analysis: &NameAnalysis,
    decl_module: crate::ModuleId,
    target_module: crate::ModuleId,
) -> HashMap<SymbolId, SymbolId> {
    let mut aliases = HashMap::new();
    let Some(target_scope) = analysis.module_scopes.get(&target_module).copied() else {
        return aliases;
    };
    for symbol in analysis.symbols.iter_symbols() {
        if symbol.module != decl_module {
            continue;
        }
        if !matches!(
            symbol.kind,
            crate::SymbolKind::Class
                | crate::SymbolKind::Interface
                | crate::SymbolKind::Enum
                | crate::SymbolKind::TypeAlias
                | crate::SymbolKind::TypeBlock
                | crate::SymbolKind::Namespace
        ) {
            continue;
        }
        let target = analysis
            .symbols
            .lookup_type_in_scope(target_scope, &symbol.name)
            .or_else(|| {
                analysis
                    .symbols
                    .lookup_value_in_scope(target_scope, &symbol.name)
            });
        if let Some(target) = target {
            aliases.insert(symbol.id, target);
        }
    }
    aliases
}

fn normalize_linked_type(
    arena: &mut TypeArena,
    ty: TypeId,
    aliases: &HashMap<SymbolId, SymbolId>,
    depth: u32,
) -> TypeId {
    if depth > 32 {
        return ty;
    }
    let next = depth + 1;
    match arena.get(ty).clone() {
        Type::Nominal { symbol, args } => {
            let symbol = aliases.get(&symbol).copied().unwrap_or(symbol);
            let args = args
                .into_iter()
                .map(|arg| normalize_linked_type(arena, arg, aliases, next))
                .collect();
            arena.nominal(symbol, args)
        }
        Type::Union(members) => {
            let members = members
                .into_iter()
                .map(|member| normalize_linked_type(arena, member, aliases, next))
                .collect::<Vec<_>>();
            arena.union(&members)
        }
        Type::Intersection(members) => {
            let members = members
                .into_iter()
                .map(|member| normalize_linked_type(arena, member, aliases, next))
                .collect::<Vec<_>>();
            arena.intersection(&members)
        }
        _ => ty,
    }
}

pub(super) fn check_implementation_links(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    diagnostics: &mut DiagnosticBag,
) {
    for link in &checked.implementation_links {
        let aliases = link_type_aliases(analysis, link.decl_module, link.target_module);
        let Some(decl_ty) = world
            .value_types
            .get(&link.decl_symbol)
            .copied()
            .or_else(|| checked.binding_types.get(&link.decl_symbol).copied())
        else {
            check_linked_nominal(world, link, &aliases, diagnostics);
            continue;
        };
        let Some(impl_ty) = world
            .value_types
            .get(&link.target_symbol)
            .copied()
            .or_else(|| checked.binding_types.get(&link.target_symbol).copied())
        else {
            check_linked_nominal(world, link, &aliases, diagnostics);
            continue;
        };
        // A top-level function link names one declared overload and the
        // implementation overload it was matched against. Compare only that
        // pair: collapsing every overload into a single union would accept a
        // contract that covers the wrong overload's errors (for example two
        // overloads whose `@Throws(...)` annotations were swapped).
        if let Some((decl_index, impl_index)) = linked_overload_pair(analysis, link) {
            if let (Some(declared), Some(implemented)) = (
                callable_throws_at(&world.arena, decl_ty, decl_index),
                callable_throws_at(&world.arena, impl_ty, impl_index),
            ) {
                let declared = normalize_linked_type(&mut world.arena, declared, &aliases, 0);
                if !crate::ty::is_assignable(world, implemented, declared) {
                    report_implementation_mismatch(
                        analysis,
                        world,
                        diagnostics,
                        link.decl_span,
                        implemented,
                        declared,
                    );
                }
                continue;
            }
        }
        let declared = throws_union(world, decl_ty);
        let declared = normalize_linked_type(&mut world.arena, declared, &aliases, 0);
        let implemented = throws_union(world, impl_ty);
        if !crate::ty::is_assignable(world, implemented, declared) {
            report_implementation_mismatch(
                analysis,
                world,
                diagnostics,
                link.decl_span,
                implemented,
                declared,
            );
        }
    }
}

fn report_implementation_mismatch(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    diagnostics: &mut DiagnosticBag,
    decl_span: Span,
    implemented: TypeId,
    declared: TypeId,
) {
    diagnostics.push(
        tsp_diagnostics::Diagnostic::error(format!(
            "implementation throws `{}` are not covered by its `.d.tsp` contract `{}`",
            world.arena.display(implemented, &analysis.symbols),
            world.arena.display(declared, &analysis.symbols),
        ))
        .with_code("E4031")
        .with_primary(
            decl_span,
            "declaration contract does not cover the implementation body",
        ),
    );
}

/// Resolves the (declared, implemented) overload indices named by a
/// top-level function link. Returns `None` for links that are not paired
/// function overloads, which fall back to the whole-set comparison.
fn linked_overload_pair(
    analysis: &NameAnalysis,
    link: &crate::ImplementationLink,
) -> Option<(usize, usize)> {
    let decl_index =
        function_overload_index(analysis, link.decl_module, link.decl_symbol, link.decl_span)?;
    let impl_index = function_overload_index(
        analysis,
        link.target_module,
        link.target_symbol,
        link.target_span,
    )?;
    Some((decl_index, impl_index))
}

/// Finds the position of the overload whose declared name occupies
/// `name_span` within `symbol.overloads` (the same ordering used by the
/// lowered `OverloadSet` type and by class-method validation).
fn function_overload_index(
    analysis: &NameAnalysis,
    module: crate::ModuleId,
    symbol: SymbolId,
    name_span: Span,
) -> Option<usize> {
    use tsp_syntax::ast::{Declaration, ModuleItem, StmtKind};

    let ast = &analysis.modules.module(module).ast;
    for item in &ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            continue;
        };
        let Declaration::Function(function) = declaration.as_ref() else {
            continue;
        };
        let Some(name) = &function.name else {
            continue;
        };
        if name.span != name_span {
            continue;
        }
        return analysis
            .symbols
            .symbol(symbol)
            .overloads
            .iter()
            .position(|candidate| *candidate == statement.id);
    }
    None
}

fn check_linked_nominal(
    world: &mut TypeWorld,
    link: &crate::ImplementationLink,
    aliases: &HashMap<SymbolId, SymbolId>,
    diagnostics: &mut DiagnosticBag,
) {
    let Some(decl_class) = world.registry.class(link.decl_symbol).cloned() else {
        return;
    };
    let Some(impl_class) = world.registry.class(link.target_symbol).cloned() else {
        return;
    };
    for (name, decl_member) in &decl_class.members {
        let Some(impl_member) = impl_class.members.get(name) else {
            continue;
        };
        for (index, impl_overload) in impl_member.overloads.iter().enumerate() {
            let Some(decl_overload) = decl_member.overloads.get(index) else {
                continue;
            };
            let Some(impl_throws) = callable_throws_at(&world.arena, impl_overload.ty, 0) else {
                continue;
            };
            let Some(decl_throws) = callable_throws_at(&world.arena, decl_overload.ty, 0) else {
                continue;
            };
            let decl_throws = normalize_linked_type(&mut world.arena, decl_throws, aliases, 0);
            if !crate::ty::is_assignable(world, impl_throws, decl_throws) {
                diagnostics.push(
                    tsp_diagnostics::Diagnostic::error(format!(
                        "method `{name}` implementation throws are not covered by its `.d.tsp` contract"
                    ))
                    .with_code("E4031")
                    .with_primary(link.decl_span, "declaration contract does not cover the implementation body"),
                );
            }
        }
        if impl_member.overloads.is_empty() {
            let decl_read =
                normalize_linked_type(&mut world.arena, decl_member.read_throws, aliases, 0);
            let decl_write =
                normalize_linked_type(&mut world.arena, decl_member.write_throws, aliases, 0);
            if !crate::ty::is_assignable(world, impl_member.read_throws, decl_read)
                || !crate::ty::is_assignable(world, impl_member.write_throws, decl_write)
            {
                diagnostics.push(
                    tsp_diagnostics::Diagnostic::error(format!(
                        "accessor `{name}` implementation throws are not covered by its `.d.tsp` contract"
                    ))
                    .with_code("E4031")
                    .with_primary(link.decl_span, "declaration contract does not cover the implementation body"),
                );
            }
        }
    }
    for (index, impl_ctor) in impl_class.constructors.iter().enumerate() {
        let Some(decl_ctor) = decl_class.constructors.get(index) else {
            continue;
        };
        let decl_throws = normalize_linked_type(&mut world.arena, decl_ctor.throws, aliases, 0);
        if !crate::ty::is_assignable(world, impl_ctor.throws, decl_throws) {
            diagnostics.push(
                tsp_diagnostics::Diagnostic::error(
                    "constructor implementation throws are not covered by its `.d.tsp` contract",
                )
                .with_code("E4031")
                .with_primary(
                    link.decl_span,
                    "declaration contract does not cover the implementation body",
                ),
            );
        }
    }
}

fn throws_union(world: &mut TypeWorld, ty: TypeId) -> TypeId {
    match world.arena.get(ty).clone() {
        Type::Callable(callable) => callable.throws,
        Type::OverloadSet(signatures) => {
            let mut errors = Vec::new();
            for signature in signatures {
                if let Some(callable) = arena_callable(&world.arena, signature) {
                    if !matches!(callable.throws, TypeId::NEVER | TypeId::ERROR) {
                        errors.push(callable.throws);
                    }
                }
            }
            union_errors(&mut world.arena, &errors)
        }
        _ => TypeId::NEVER,
    }
}
