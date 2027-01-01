//! Optional `@Throws(...)` inference for implementation declarations.
//!
//! Declarations in `.tsp` files with a body and no `@Throws` annotation
//! aggregate the unhandled errors of their body. The aggregate is propagated
//! over the call graph to a fixed point without re-running type checking.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::{
    Annotation, ClassMember, Declaration, InterfaceMember, ModuleItem, NamespaceItem, Statement,
    StmtKind,
};

use tsp_syntax::ast::NodeId;

use crate::check::{CallArgument, ResolvedCall, TypeCheckResult};
use crate::symbol::SymbolId;
use crate::ty::{CallableType, Type, TypeArena, TypeId, TypeWorld};
use crate::ModuleNodeId;
use crate::NameAnalysis;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThrowsTarget {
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
    Getter {
        owner: SymbolId,
        name: String,
    },
    Setter {
        owner: SymbolId,
        name: String,
    },
    Closure {
        span: Span,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ThrowsTargetInfo {
    pub span: Span,
    pub target: ThrowsTarget,
    pub infer: bool,
    /// For constructors this also lists instance field initializer spans,
    /// whose synchronous throws are part of every construction path.
    pub extra_body_spans: Vec<Span>,
}

/// Collects declaration and closure targets that may participate in throws
/// inference. Bodyless declarations and `.d.tsp` modules are intentionally
/// excluded: omitting `@Throws` there continues to mean `never`.
pub(crate) fn collect_targets(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> Vec<ThrowsTargetInfo> {
    let mut out = Vec::new();
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                collect_statement(analysis, statement, &mut out);
            }
        }
    }
    // Every anonymous arrow / generator / trailing closure recorded by the
    // checker is an independent inferred callable contract.
    for (&span, &ty) in checked.closure_types.iter() {
        if matches!(
            world.arena.get(ty),
            Type::Callable(callable) if callable.is_async
        ) {
            continue;
        }
        if !out.iter().any(|target| target.span == span) {
            out.push(ThrowsTargetInfo {
                span,
                target: ThrowsTarget::Closure { span },
                infer: true,
                extra_body_spans: Vec::new(),
            });
        }
    }
    out
}

fn collect_statement(
    analysis: &NameAnalysis,
    statement: &Statement,
    out: &mut Vec<ThrowsTargetInfo>,
) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    collect_declaration(analysis, statement.id, declaration, out);
}

fn collect_declaration(
    analysis: &NameAnalysis,
    node: NodeId,
    declaration: &Declaration,
    out: &mut Vec<ThrowsTargetInfo>,
) {
    match declaration {
        Declaration::Function(function) => {
            if function.is_async {
                return;
            }
            let Some(_body) = &function.body else {
                return;
            };
            let Some(symbol) = function
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let overload_index = analysis
                .symbols
                .symbol(symbol)
                .overloads
                .iter()
                .position(|candidate| *candidate == node)
                .unwrap_or(0);
            out.push(ThrowsTargetInfo {
                span: function.span,
                target: ThrowsTarget::Function {
                    symbol,
                    overload_index,
                },
                infer: !has_throws_annotation(analysis, &function.annotations),
                extra_body_spans: Vec::new(),
            });
        }
        Declaration::Class(class) => {
            let Some(owner) = class
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let field_initializer_spans: Vec<Span> = class
                .members
                .iter()
                .filter_map(|member| match member {
                    ClassMember::Field {
                        default: Some(default),
                        is_static: false,
                        ..
                    } => Some(default.span),
                    _ => None,
                })
                .collect();
            let mut methods = HashMap::<String, usize>::new();
            let mut constructors = 0usize;
            for member in &class.members {
                match member {
                    ClassMember::Method {
                        name,
                        body,
                        annotations,
                        is_async,
                        span,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if let Some(_body) = body {
                            if !*is_async {
                                out.push(ThrowsTargetInfo {
                                    span: *span,
                                    target: ThrowsTarget::Method {
                                        owner,
                                        name: name.name.clone(),
                                        overload_index: *index,
                                    },
                                    infer: !has_throws_annotation(analysis, annotations),
                                    extra_body_spans: Vec::new(),
                                });
                            }
                        }
                        *index += 1;
                    }
                    ClassMember::Constructor {
                        annotations,
                        body,
                        span,
                        ..
                    } => {
                        if body.is_some() {
                            out.push(ThrowsTargetInfo {
                                span: *span,
                                target: ThrowsTarget::Constructor {
                                    owner,
                                    overload_index: constructors,
                                },
                                infer: !has_throws_annotation(analysis, annotations),
                                extra_body_spans: field_initializer_spans.clone(),
                            });
                        }
                        constructors += 1;
                    }
                    ClassMember::Getter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Getter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    ClassMember::Setter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Setter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
            // A class without an explicit constructor still has an implicit
            // default constructor in the registry. Instance field
            // initializers run on that construction path too.
            if constructors == 0 && !field_initializer_spans.is_empty() {
                out.push(ThrowsTargetInfo {
                    span: class.span,
                    target: ThrowsTarget::Constructor {
                        owner,
                        overload_index: 0,
                    },
                    infer: true,
                    extra_body_spans: field_initializer_spans,
                });
            }
        }
        Declaration::Interface(interface) => {
            let Some(owner) = analysis.span_refs.get(&interface.name.span).copied() else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            for member in &interface.members {
                match member {
                    InterfaceMember::Method {
                        name,
                        body,
                        annotations,
                        span,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if body.is_some() {
                            out.push(ThrowsTargetInfo {
                                span: *span,
                                target: ThrowsTarget::Method {
                                    owner,
                                    name: name.name.clone(),
                                    overload_index: *index,
                                },
                                infer: !has_throws_annotation(analysis, annotations),
                                extra_body_spans: Vec::new(),
                            });
                        }
                        *index += 1;
                    }
                    InterfaceMember::Getter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Getter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    InterfaceMember::Setter {
                        name,
                        annotations,
                        body: Some(_),
                        span,
                        ..
                    } => {
                        out.push(ThrowsTargetInfo {
                            span: *span,
                            target: ThrowsTarget::Setter {
                                owner,
                                name: name.name.clone(),
                            },
                            infer: !has_throws_annotation(analysis, annotations),
                            extra_body_spans: Vec::new(),
                        });
                    }
                    _ => {}
                }
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    collect_statement(analysis, statement, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement(analysis, statement, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn has_throws_annotation(analysis: &NameAnalysis, annotations: &[Annotation]) -> bool {
    annotations.iter().any(|annotation| {
        analysis
            .span_refs
            .get(&annotation.name.span)
            .copied()
            .is_some_and(|symbol| {
                let info = analysis.symbols.symbol(symbol);
                info.kind == crate::SymbolKind::Macro
                    && info.module == analysis.modules.std
                    && info.name == "Throws"
            })
    })
}

/// Effective `@Throws` contract of every declaration target after inference.
pub(crate) fn body_contracts(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> HashMap<Span, TypeId> {
    let mut out = HashMap::new();
    for target in collect_targets(analysis, world, checked) {
        if matches!(target.target, ThrowsTarget::Closure { .. }) {
            continue;
        }
        if let Some(throws) = target_throws(world, checked, &target.target) {
            out.insert(target.span, throws);
        }
    }
    out
}

fn target_throws(
    world: &TypeWorld,
    checked: &TypeCheckResult,
    target: &ThrowsTarget,
) -> Option<TypeId> {
    match target {
        ThrowsTarget::Function {
            symbol,
            overload_index,
        } => {
            let ty = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())?;
            callable_throws_at(&world.arena, ty, *overload_index)
        }
        ThrowsTarget::Method {
            owner,
            name,
            overload_index,
        } => world
            .registry
            .member(*owner, name)?
            .overloads
            .get(*overload_index)
            .and_then(|signature| callable_throws_at(&world.arena, signature.ty, 0)),
        ThrowsTarget::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .class(*owner)?
            .constructors
            .get(*overload_index)
            .map(|constructor| constructor.throws),
        ThrowsTarget::Getter { owner, name } => {
            Some(world.registry.member(*owner, name)?.read_throws)
        }
        ThrowsTarget::Setter { owner, name } => {
            Some(world.registry.member(*owner, name)?.write_throws)
        }
        ThrowsTarget::Closure { .. } => None,
    }
}

fn callable_throws_at(arena: &TypeArena, ty: TypeId, index: usize) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(callable) if index == 0 => Some(callable.throws),
        Type::OverloadSet(signatures) => {
            let signature = *signatures.get(index)?;
            match arena.get(signature) {
                Type::Callable(callable) => Some(callable.throws),
                _ => None,
            }
        }
        _ => None,
    }
}

fn replace_callable_throws(
    arena: &mut TypeArena,
    ty: TypeId,
    index: usize,
    throws: TypeId,
) -> Option<TypeId> {
    match arena.get(ty).clone() {
        Type::Callable(mut callable) if index == 0 => {
            if callable.throws == throws {
                return None;
            }
            callable.throws = throws;
            Some(arena.intern(Type::Callable(callable)))
        }
        Type::OverloadSet(mut signatures) => {
            let old = *signatures.get(index)?;
            let new = replace_callable_throws(arena, old, 0, throws)?;
            signatures[index] = new;
            Some(arena.intern(Type::OverloadSet(signatures)))
        }
        _ => None,
    }
}

fn update_target(
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    target: &ThrowsTarget,
    throws: TypeId,
) -> bool {
    match target {
        ThrowsTarget::Function {
            symbol,
            overload_index,
        } => {
            let Some(old_ty) = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())
            else {
                return false;
            };
            let Some(new_ty) =
                replace_callable_throws(&mut world.arena, old_ty, *overload_index, throws)
            else {
                return false;
            };
            world.value_types.insert(*symbol, new_ty);
            if checked.binding_types.contains_key(symbol) {
                checked.binding_types.insert(*symbol, new_ty);
            }
            true
        }
        ThrowsTarget::Method {
            owner,
            name,
            overload_index,
        } => {
            let Some(old_ty) = world
                .registry
                .member(*owner, name)
                .and_then(|member| member.overloads.get(*overload_index))
                .map(|signature| signature.ty)
            else {
                return false;
            };
            let Some(new_ty) = replace_callable_throws(&mut world.arena, old_ty, 0, throws) else {
                return false;
            };
            world.registry.replace_method_overload(
                &mut world.arena,
                *owner,
                name,
                *overload_index,
                new_ty,
            )
        }
        ThrowsTarget::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .replace_constructor_throws(*owner, *overload_index, throws),
        ThrowsTarget::Getter { owner, name } => world
            .registry
            .replace_accessor_throws(*owner, name, true, throws),
        ThrowsTarget::Setter { owner, name } => world
            .registry
            .replace_accessor_throws(*owner, name, false, throws),
        ThrowsTarget::Closure { span } => {
            let Some(old_ty) = checked.closure_types.get(span).copied() else {
                return false;
            };
            let Some(new_ty) = replace_callable_throws(&mut world.arena, old_ty, 0, throws) else {
                return false;
            };
            checked.closure_types.insert(*span, new_ty);
            // Keep expression types in sync so callback forwarding and
            // immediate invocation observe the updated callable signature.
            let keys: Vec<ModuleNodeId> = checked
                .expr_spans
                .iter()
                .filter(|(key, expr_span)| {
                    **expr_span == *span && checked.expr_types.get(key).copied() == Some(old_ty)
                })
                .map(|(key, _)| *key)
                .collect();
            for key in keys {
                checked.expr_types.insert(key, new_ty);
            }
            true
        }
    }
}

fn union_errors(arena: &mut TypeArena, members: &[TypeId]) -> TypeId {
    let mut members: Vec<TypeId> = members
        .iter()
        .copied()
        .filter(|ty| !matches!(*ty, TypeId::NEVER | TypeId::ERROR))
        .collect();
    members.sort_unstable();
    members.dedup();
    match members.as_slice() {
        [] => TypeId::NEVER,
        [only] => *only,
        _ => arena.union(&members),
    }
}

/// Infers omitted `@Throws(...)` contracts to a fixed point using supplied
/// body results, then refreshes call throws after each round.
pub(crate) fn apply_round(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    targets: &[ThrowsTargetInfo],
    throw_bodies: &HashMap<Span, Vec<TypeId>>,
) -> bool {
    let _ = analysis;
    let mut changed = false;
    for target in targets {
        if !target.infer {
            continue;
        }
        let mut members = throw_bodies.get(&target.span).cloned().unwrap_or_default();
        let mut has_body = !members.is_empty() || throw_bodies.contains_key(&target.span);
        for span in &target.extra_body_spans {
            if let Some(extra) = throw_bodies.get(span) {
                has_body = true;
                members.extend(extra.iter().copied());
            }
        }
        if matches!(target.target, ThrowsTarget::Closure { .. }) {
            if !has_body {
                continue;
            }
        } else if !has_body {
            continue;
        }
        let inferred = union_errors(&mut world.arena, &members);
        changed |= update_target(world, checked, &target.target, inferred);
    }
    changed
}

fn selected_signature(
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    module: crate::ModuleId,
    node: NodeId,
    resolved: &ResolvedCall,
) -> Option<TypeId> {
    match resolved {
        ResolvedCall::Function {
            symbol,
            overload_index,
        } => {
            let ty = world
                .value_types
                .get(symbol)
                .copied()
                .or_else(|| checked.binding_types.get(symbol).copied())?;
            select_overload(&world.arena, ty, *overload_index)
        }
        ResolvedCall::Method {
            owner,
            name,
            overload_index,
        } => world
            .registry
            .member(*owner, name)?
            .overloads
            .get(*overload_index)
            .map(|signature| signature.ty),
        ResolvedCall::Constructor {
            class_symbol,
            overload_index,
        } => {
            let constructor = world
                .registry
                .class(*class_symbol)?
                .constructors
                .get(*overload_index)?;
            Some(world.arena.intern(Type::Callable(constructor.clone())))
        }
        ResolvedCall::ConstructValue { targets } => {
            let _ = (module, node);
            // Each target is a constructor signature; union their throws below.
            let mut ids = Vec::new();
            for (class, index) in targets {
                if let Some(constructor) = world
                    .registry
                    .class(*class)
                    .and_then(|info| info.constructors.get(*index))
                {
                    let mut c = constructor.clone();
                    c.throws = constructor.throws;
                    ids.push(world.arena.intern(Type::Callable(c)));
                }
            }
            if ids.is_empty() {
                None
            } else {
                let mut all = Vec::new();
                for id in ids {
                    all.push(id);
                }
                Some(world.arena.intern(Type::OverloadSet(all)))
            }
        }
        ResolvedCall::OverloadValue { index } => {
            let callee_ty = checked
                .call_callee_types
                .get(&(module, node))
                .copied()
                .unwrap_or(TypeId::UNKNOWN);
            select_overload(&world.arena, callee_ty, *index)
        }
        ResolvedCall::CallableValue => checked.call_callee_types.get(&(module, node)).copied(),
        ResolvedCall::OperatorProtocol { .. } => None,
    }
}

fn select_overload(arena: &TypeArena, ty: TypeId, index: usize) -> Option<TypeId> {
    match arena.get(ty) {
        Type::Callable(_) if index == 0 => Some(ty),
        Type::OverloadSet(signatures) => signatures.get(index).copied(),
        _ => None,
    }
}

fn callable_throws_in(world: &mut TypeWorld, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
    if depth > 32 {
        return;
    }
    let kind = world.arena.get(ty).clone();
    match kind {
        Type::Callable(callable) => {
            if !matches!(
                callable.throws,
                TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN
            ) {
                out.push(callable.throws);
            }
        }
        Type::OverloadSet(items) | Type::Union(items) => {
            for item in items {
                callable_throws_in(world, item, out, depth + 1);
            }
        }
        Type::Intersection(items) => {
            for item in items {
                callable_throws_in(world, item, out, depth + 1);
            }
        }
        Type::Nominal { symbol, args } => {
            let Some(signatures) = world.registry.call_signatures(symbol) else {
                return;
            };
            let params: Vec<SymbolId> = world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
                .unwrap_or_default();
            let mut subst = HashMap::new();
            for (param, arg) in params.iter().zip(args.iter()) {
                subst.insert(*param, *arg);
            }
            let signatures = signatures.to_vec();
            for signature in signatures {
                let throws = crate::ty::substitute(&mut world.arena, signature.throws, &subst);
                if !matches!(throws, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
                    out.push(throws);
                }
            }
        }
        _ => {}
    }
}

/// Recomputes every recorded call's synchronous error union from the current
/// inferred declaration contracts and callback arguments.
pub(crate) fn refresh_call_throws(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) -> bool {
    let keys: Vec<ModuleNodeId> = checked.resolved_calls.keys().copied().collect();
    let mut changed = false;
    for key in keys {
        let Some(resolved) = checked.resolved_calls.get(&key).cloned() else {
            continue;
        };
        // `selected_signature` can intern temporary types for construct values.
        let Some(signature_ty) = selected_signature(world, checked, key.0, key.1, &resolved) else {
            continue;
        };
        let Some((throws, throws_params)) = signature_throws_and_params(world, signature_ty) else {
            continue;
        };
        let subst = checked
            .call_substitutions
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let base = crate::ty::substitute(&mut world.arena, throws, &subst);
        let mut errors = Vec::new();
        if !matches!(base, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            errors.push(base);
        }
        if !throws_params.is_empty() {
            if let Some(slots) = checked.call_argument_slots.get(&key).cloned() {
                for slot in slots {
                    if !throws_params.contains(&slot.param_index) {
                        continue;
                    }
                    let actual =
                        argument_callable_type(analysis, world, checked, key.0, slot.argument);
                    if let Some(actual) = actual {
                        callable_throws_in(world, actual, &mut errors, 0);
                    }
                }
            }
        }
        let next = union_errors(&mut world.arena, &errors);
        if next == TypeId::NEVER {
            if checked.call_throws.remove(&key).is_some() {
                changed = true;
            }
        } else if checked.call_throws.get(&key).copied() != Some(next) {
            checked.call_throws.insert(key, next);
            changed = true;
        }
    }
    changed
}

fn argument_callable_type(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
    module: crate::ModuleId,
    argument: CallArgument,
) -> Option<TypeId> {
    match argument {
        CallArgument::Expr(node) => {
            if let Some(symbol) = analysis.value_refs.get(&(module, node)) {
                if let Some(ty) = world.value_types.get(symbol) {
                    return Some(*ty);
                }
            }
            checked
                .expr_types
                .get(&(module, node))
                .copied()
                .or_else(|| {
                    checked
                        .expr_spans
                        .get(&(module, node))
                        .and_then(|span| checked.closure_types.get(span).copied())
                })
        }
        CallArgument::TrailingClosure(span) => checked.closure_types.get(&span).copied(),
    }
}

fn signature_throws_and_params(world: &mut TypeWorld, ty: TypeId) -> Option<(TypeId, Vec<usize>)> {
    match world.arena.get(ty).clone() {
        Type::Callable(callable) => Some((callable.throws, callable.throws_params)),
        Type::OverloadSet(signatures)
        | Type::Union(signatures)
        | Type::Intersection(signatures) => {
            let mut throws = Vec::new();
            let mut params = Vec::new();
            for signature in signatures {
                if let Some((member_throws, member_params)) =
                    signature_throws_and_params(world, signature)
                {
                    throws.push(member_throws);
                    params.extend(member_params);
                }
            }
            let throws = union_errors(&mut world.arena, &throws);
            params.sort_unstable();
            params.dedup();
            Some((throws, params))
        }
        Type::Nominal { symbol, args } => {
            let signatures = world.registry.call_signatures(symbol)?.to_vec();
            let type_params: Vec<SymbolId> = world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
                .unwrap_or_default();
            let mut subst = HashMap::new();
            for (param, arg) in type_params.iter().zip(args.iter()) {
                subst.insert(*param, *arg);
            }
            let mut throws = Vec::new();
            let mut params = Vec::new();
            for signature in signatures {
                let member_throws =
                    crate::ty::substitute(&mut world.arena, signature.throws, &subst);
                throws.push(member_throws);
                params.extend(signature.throws_params.iter().copied());
            }
            let throws = union_errors(&mut world.arena, &throws);
            params.sort_unstable();
            params.dedup();
            Some((throws, params))
        }
        _ => None,
    }
}

fn arena_callable(arena: &TypeArena, ty: TypeId) -> Option<CallableType> {
    match arena.get(ty) {
        Type::Callable(callable) => Some(callable.clone()),
        _ => None,
    }
}

/// Final map of inferred throws for declarations that omitted `@Throws`.
pub(crate) fn inferred_throws(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    targets: &[ThrowsTargetInfo],
) -> HashMap<Span, TypeId> {
    let mut out = HashMap::new();
    for target in targets {
        if !target.infer {
            continue;
        }
        if let Some(throws) = target_throws(world, checked, &target.target) {
            out.insert(target.span, throws);
        }
    }
    let _ = (analysis, &mut world.arena);
    out
}

/// Validates inferred/explicit throws after inference has updated effective
/// signatures: implementation links against `.d.tsp` contracts and overrides
/// against base/interface members.
pub(crate) fn check_contracts(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &TypeCheckResult,
    targets: &[ThrowsTargetInfo],
    inferred_spans: &HashSet<Span>,
) -> DiagnosticBag {
    let mut diagnostics = DiagnosticBag::new();
    check_overrides(world, targets, inferred_spans, &mut diagnostics);
    check_implementation_links(analysis, world, checked, &mut diagnostics);
    diagnostics
}

fn check_overrides(
    world: &mut TypeWorld,
    targets: &[ThrowsTargetInfo],
    inferred_spans: &HashSet<Span>,
    diagnostics: &mut DiagnosticBag,
) {
    for target in targets {
        let (owner, name, member_kind) = match &target.target {
            ThrowsTarget::Method {
                owner,
                name,
                overload_index,
            } => (*owner, name.clone(), Some((*overload_index, true))),
            ThrowsTarget::Getter { owner, name } => (*owner, name.clone(), None),
            ThrowsTarget::Setter { owner, name } => (*owner, name.clone(), None),
            _ => continue,
        };
        if world.registry.class(owner).is_none() && world.registry.interface(owner).is_none() {
            continue;
        }
        let Some(child) = world
            .registry
            .class(owner)
            .and_then(|info| info.members.get(&name))
            .or_else(|| {
                world
                    .registry
                    .interface(owner)
                    .and_then(|info| info.members.get(&name))
            })
            .cloned()
        else {
            continue;
        };
        let (child_read, child_write, method_index) = match member_kind {
            Some((index, _)) => (
                child
                    .overloads
                    .get(index)
                    .and_then(|sig| callable_throws_at(&world.arena, sig.ty, 0)),
                None,
                Some(index),
            ),
            None => (Some(child.read_throws), Some(child.write_throws), None),
        };
        let is_setter = matches!(target.target, ThrowsTarget::Setter { .. });
        let supertypes = indirect_supertypes(world, owner);
        let mut incompatible = false;
        for (ancestor, subst) in supertypes {
            let Some(parent) = world
                .registry
                .class(ancestor)
                .and_then(|info| info.members.get(&name))
                .or_else(|| {
                    world
                        .registry
                        .interface(ancestor)
                        .and_then(|info| info.members.get(&name))
                })
                .cloned()
            else {
                continue;
            };
            let parent_span = find_member_target_span(targets, ancestor, &name, method_index);
            let parent_inferred = parent_span.is_some_and(|span| inferred_spans.contains(&span));
            if !target.infer && !parent_inferred {
                continue;
            }
            if let Some(index) = method_index {
                let Some(parent_sig) = parent.overloads.get(index) else {
                    continue;
                };
                let Some(parent_throws) = callable_throws_at(&world.arena, parent_sig.ty, 0) else {
                    continue;
                };
                let parent_throws = crate::ty::substitute(&mut world.arena, parent_throws, &subst);
                if let Some(child_throws) = child_read {
                    if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                        incompatible = true;
                        break;
                    }
                }
            } else if is_setter {
                if let Some(child_throws) = child_write {
                    let parent_throws =
                        crate::ty::substitute(&mut world.arena, parent.write_throws, &subst);
                    if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                        incompatible = true;
                        break;
                    }
                }
            } else if let Some(child_throws) = child_read {
                let parent_throws =
                    crate::ty::substitute(&mut world.arena, parent.read_throws, &subst);
                if !crate::ty::is_assignable(world, child_throws, parent_throws) {
                    incompatible = true;
                    break;
                }
            }
        }
        if incompatible {
            diagnostics.push(
                tsp_diagnostics::Diagnostic::error(format!(
                    "member `{name}` has inferred or declared throws that exceed its inherited contract"
                ))
                .with_code("E3014")
                .with_primary(target.span, "throws are not covered by the base or interface member"),
            );
        }
    }
}

fn find_member_target_span(
    targets: &[ThrowsTargetInfo],
    owner: SymbolId,
    name: &str,
    method_index: Option<usize>,
) -> Option<Span> {
    targets
        .iter()
        .find_map(|target| match (&target.target, method_index) {
            (
                ThrowsTarget::Method {
                    owner: candidate_owner,
                    name: candidate_name,
                    overload_index,
                },
                Some(index),
            ) if *candidate_owner == owner
                && candidate_name == name
                && *overload_index == index =>
            {
                Some(target.span)
            }
            (
                ThrowsTarget::Getter {
                    owner: candidate_owner,
                    name: candidate_name,
                },
                None,
            ) if *candidate_owner == owner && candidate_name == name => Some(target.span),
            _ => None,
        })
}

fn indirect_supertypes(
    world: &mut TypeWorld,
    symbol: SymbolId,
) -> Vec<(SymbolId, HashMap<SymbolId, TypeId>)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(symbol);
    let root = world.registry.class(symbol).and_then(|info| {
        let _ = info;
        None::<TypeId>
    });
    let _ = root;
    let direct = supertype_ids(world, symbol);
    for (super_ty, subst) in direct {
        collect_supertype(world, super_ty, subst, &mut seen, &mut out, 0);
    }
    out
}

fn supertype_ids(
    world: &mut TypeWorld,
    symbol: SymbolId,
) -> Vec<(TypeId, HashMap<SymbolId, TypeId>)> {
    let supers = world.registry.supertypes(symbol);
    let params: Vec<SymbolId> = world
        .registry
        .class(symbol)
        .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        .or_else(|| {
            world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for super_ty in supers {
        let mut subst = HashMap::new();
        if let Type::Nominal { args, .. } = world.arena.get(super_ty).clone() {
            for (param, arg) in params.iter().zip(args) {
                subst.insert(*param, arg);
            }
        }
        let super_ty = crate::ty::substitute(&mut world.arena, super_ty, &subst);
        out.push((super_ty, subst));
    }
    out
}

fn collect_supertype(
    world: &mut TypeWorld,
    super_ty: TypeId,
    outer: HashMap<SymbolId, TypeId>,
    seen: &mut HashSet<SymbolId>,
    out: &mut Vec<(SymbolId, HashMap<SymbolId, TypeId>)>,
    depth: u32,
) {
    if depth > 32 {
        return;
    }
    let Type::Nominal { symbol, args } = world.arena.get(super_ty).clone() else {
        return;
    };
    if !seen.insert(symbol) {
        return;
    }
    let mut subst = outer.clone();
    let params: Vec<SymbolId> = world
        .registry
        .class(symbol)
        .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        .or_else(|| {
            world
                .registry
                .interface(symbol)
                .map(|info| info.type_params.iter().map(|param| param.symbol).collect())
        })
        .unwrap_or_default();
    for (param, arg) in params.iter().zip(args) {
        let arg = crate::ty::substitute(&mut world.arena, arg, &outer);
        subst.insert(*param, arg);
    }
    out.push((symbol, subst.clone()));
    for (next_ty, _) in supertype_ids(world, symbol) {
        let next_ty = crate::ty::substitute(&mut world.arena, next_ty, &subst);
        collect_supertype(world, next_ty, subst.clone(), seen, out, depth + 1);
    }
}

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

fn check_implementation_links(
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
        let declared = throws_union(world, decl_ty);
        let declared = normalize_linked_type(&mut world.arena, declared, &aliases, 0);
        let implemented = throws_union(world, impl_ty);
        if !crate::ty::is_assignable(world, implemented, declared) {
            diagnostics.push(
                tsp_diagnostics::Diagnostic::error(format!(
                    "implementation throws `{}` are not covered by its `.d.tsp` contract `{}`",
                    world.arena.display(implemented, &analysis.symbols),
                    world.arena.display(declared, &analysis.symbols),
                ))
                .with_code("E4031")
                .with_primary(
                    link.decl_span,
                    "declaration contract does not cover the implementation body",
                ),
            );
        }
    }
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
