//! Parameter-level effect inference and non-escaping validation.
//!
//! `@Inject(fn)` forwards a callback's capability requirement to callers of the
//! enclosing callable. The callback itself is only borrowed for the duration of
//! that call, so it may be invoked or forwarded to another `@Inject` slot but
//! may not escape. Implementation bodies in `.tsp` files infer this contract
//! when the declaration head does not spell out an `@Inject(...)` contract.
//!
//! The pass is split into focused modules:
//!
//! - [`collect`] finds body-bearing declarations that may infer parameters;
//! - [`scan`] walks bodies to classify callback parameter usage;
//! - [`capture`] handles closures and nested declarations during scanning;
//! - [`rewrite`] writes inferred parameter indices back into signatures.

mod capture;
mod collect;
mod rewrite;
mod scan;

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{Annotation, BlockStmt, Parameter};

use super::{TypeCheckResult, TypeChecker};
use crate::is_std_macro_annotation;
use crate::symbol::SymbolId;
use crate::ty::{Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

use collect::collect_declarations;
use rewrite::add_inject_params;
use scan::UsageScanner;

type ModuleId = crate::ModuleId;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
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
        owner: SymbolId,
        overload_index: usize,
    },
}

struct DeclarationInfo<'a> {
    module: ModuleId,
    annotations: &'a [Annotation],
    params: &'a [Parameter],
    body: &'a BlockStmt,
    target: Target,
}

#[derive(Clone)]
struct ParamInfo {
    index: usize,
    symbol: SymbolId,
    name: String,
    callable: bool,
    explicit: bool,
}

#[derive(Default)]
struct Usage {
    allowed: bool,
    escape: Option<Span>,
}

/// Infer `@Inject(fn)` metadata in `.tsp` implementation bodies. Calls are
/// rechecked after each fixed-point round so forwarding through another
/// inferred higher-order function becomes visible.
pub(crate) fn infer(analysis: &NameAnalysis, world: &mut TypeWorld) -> Option<TypeCheckResult> {
    let declarations = collect_declarations(analysis);
    if !declarations
        .iter()
        .any(|d| !d.params.is_empty() && !has_inject_annotation(analysis, d.annotations))
    {
        return None;
    }

    let base_world_diagnostics = world.diagnostics.len();
    let mut checked = TypeChecker::new(analysis, world).check_modules();
    let mut any_changed = false;
    for _ in 0..32 {
        let mut inferred = Vec::<(Target, Vec<usize>)>::new();
        for declaration in &declarations {
            let Some(infos) = parameter_infos(analysis, world, &checked, declaration) else {
                continue;
            };
            if has_inject_annotation(analysis, declaration.annotations) {
                continue;
            }
            let mut scanner =
                UsageScanner::new(analysis, world, &checked, declaration.module, &infos);
            scan_parameters(&mut scanner, declaration);
            let indices: Vec<usize> = infos
                .iter()
                .enumerate()
                .filter_map(|(slot, param)| {
                    let usage = &scanner.usage[slot];
                    (param.callable && usage.allowed && usage.escape.is_none())
                        .then_some(param.index)
                })
                .collect();
            if !indices.is_empty() {
                inferred.push((declaration.target.clone(), indices));
            }
        }

        let mut changed = false;
        for (target, indices) in inferred {
            changed |= add_inject_params(world, &mut checked, target, &indices);
        }
        if !changed {
            break;
        }
        any_changed = true;
    }
    let needs_recheck = any_changed
        && checked.diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.code.as_deref(),
                Some("E3014" | "E3018" | "E3019" | "E3024" | "E3055")
            )
        });
    if needs_recheck {
        world.diagnostics.truncate(base_world_diagnostics);
        return Some(TypeChecker::new(analysis, world).check_modules());
    }
    Some(checked)
}

/// Validate explicit `@Inject(fn)` parameters after the final type-check.
pub(crate) fn check_non_escaping(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> DiagnosticBag {
    let mut diagnostics = DiagnosticBag::new();
    for declaration in collect_declarations(analysis) {
        let Some(infos) = parameter_infos(analysis, world, checked, &declaration) else {
            continue;
        };
        if !infos.iter().any(|param| param.explicit) {
            continue;
        }
        let mut scanner = UsageScanner::new(analysis, world, checked, declaration.module, &infos);
        scan_parameters(&mut scanner, &declaration);
        for (slot, param) in infos.iter().enumerate() {
            if !param.explicit {
                continue;
            }
            let Some(span) = scanner.usage[slot].escape else {
                continue;
            };
            diagnostics.push(
                Diagnostic::error(format!(
                    "`@Inject({name})` parameter `{name}` escapes this call",
                    name = param.name
                ))
                .with_code("E4075")
                .with_primary(span, "callback escapes here")
                .with_secondary(
                    parameter_span(&declaration, param.index),
                    "declared non-escaping by this `@Inject` annotation",
                ),
            );
        }
    }
    diagnostics
}

fn scan_parameters(scanner: &mut UsageScanner<'_>, declaration: &DeclarationInfo<'_>) {
    for param in declaration.params {
        if let Some(default) = &param.default {
            scanner.scan_expr(default, false);
        }
    }
    scanner.scan_block(declaration.body, false);
}

fn parameter_span(declaration: &DeclarationInfo<'_>, index: usize) -> Span {
    declaration
        .params
        .get(index)
        .map_or(declaration.body.span, |param| param.span)
}

fn parameter_infos(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
    declaration: &DeclarationInfo<'_>,
) -> Option<Vec<ParamInfo>> {
    let explicit = explicit_inject_params(analysis, declaration.annotations, declaration.params);
    let mut infos = Vec::new();
    for (index, param) in declaration.params.iter().enumerate() {
        let tsp_syntax::ast::BindingPattern::Ident { name, .. } = &param.pattern else {
            continue;
        };
        let Some(symbol) = analysis.span_refs.get(&name.span).copied() else {
            continue;
        };
        let ty = checked
            .binding_types
            .get(&symbol)
            .copied()
            .or_else(|| world.value_types.get(&symbol).copied())
            .unwrap_or(TypeId::UNKNOWN);
        let callable = type_is_callable(&world.arena, &world.registry, ty, 0);
        infos.push(ParamInfo {
            index,
            symbol,
            name: name.name.clone(),
            callable,
            explicit: callable && explicit.contains(&index),
        });
    }
    (!infos.is_empty()).then_some(infos)
}

fn type_is_callable(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match arena.get(ty) {
        Type::Callable(_) => true,
        Type::OverloadSet(items) => items
            .iter()
            .any(|item| type_is_callable(arena, registry, *item, depth + 1)),
        Type::Nominal { symbol, .. } => registry.interface(*symbol).is_some_and(|info| {
            !info.call_signatures.is_empty() || !info.construct_signatures.is_empty()
        }),
        Type::Union(items) => {
            !items.is_empty()
                && items.iter().all(|item| {
                    matches!(arena.get(*item), Type::Null | Type::Undefined)
                        || type_is_callable(arena, registry, *item, depth + 1)
                })
        }
        Type::Intersection(items) => items
            .iter()
            .any(|item| type_is_callable(arena, registry, *item, depth + 1)),
        _ => false,
    }
}

fn explicit_inject_params(
    analysis: &NameAnalysis,
    annotations: &[Annotation],
    params: &[Parameter],
) -> HashSet<usize> {
    let mut out = HashSet::new();
    for annotation in annotations {
        if !is_inject_annotation(analysis, annotation) {
            continue;
        }
        for argument in annotation.arguments.iter().flatten() {
            let Some((name, _)) = crate::ty::lower::annotation_param_name(argument) else {
                continue;
            };
            if let Some(index) = params.iter().position(|param| {
                matches!(&param.pattern, tsp_syntax::ast::BindingPattern::Ident { name: ident, .. } if ident.name == name)
            }) {
                out.insert(index);
            }
        }
    }
    out
}

fn has_inject_annotation(analysis: &NameAnalysis, annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| is_inject_annotation(analysis, annotation))
}

fn is_inject_annotation(analysis: &NameAnalysis, annotation: &Annotation) -> bool {
    is_std_macro_annotation(analysis, annotation, "Inject")
}
