//! Overload selection and per-declaration signature rendering.

use tsp_syntax::ast::{ClassDeclaration, ClassMember, InterfaceDeclaration, InterfaceMember};

use crate::handlers::ast_index::{DeclEntry, DeclKind, ModuleIndex, OwnerKind};
use crate::handlers::format;
use tsp_sema::effects::AccessorKind;
use tsp_sema::ty::Type;
use tsp_sema::ty::TypeId;
use tsp_sema::{SemanticModel, SymbolId};

pub(super) fn select_overload_entry<'i, 'ast>(
    index: &'i ModuleIndex<'ast>,
    base: &'i DeclEntry<'ast>,
    overload_index: Option<usize>,
) -> &'i DeclEntry<'ast> {
    let Some(index_in_group) = overload_index else {
        return base;
    };
    if !is_overloadable(base) {
        return base;
    }
    let matching: Vec<&DeclEntry> = index
        .decls
        .iter()
        .filter(|entry| {
            entry.name == base.name
                && entry.owner.kind == base.owner.kind
                && entry.owner.name == base.owner.name
                && is_overloadable(entry)
                && same_category(entry, base)
        })
        .collect();
    matching.get(index_in_group).copied().unwrap_or(base)
}

fn is_overloadable(entry: &DeclEntry<'_>) -> bool {
    matches!(
        entry.kind,
        DeclKind::Function(_)
            | DeclKind::ClassMember {
                member: ClassMember::Method { .. },
                ..
            }
            | DeclKind::InterfaceMember {
                member: InterfaceMember::Method { .. },
                ..
            }
    )
}

fn same_category(left: &DeclEntry<'_>, right: &DeclEntry<'_>) -> bool {
    matches!(
        (&left.kind, &right.kind),
        (DeclKind::Function(_), DeclKind::Function(_))
            | (
                DeclKind::ClassMember {
                    member: ClassMember::Method { .. },
                    ..
                },
                DeclKind::ClassMember {
                    member: ClassMember::Method { .. },
                    ..
                }
            )
            | (
                DeclKind::InterfaceMember {
                    member: InterfaceMember::Method { .. },
                    ..
                },
                DeclKind::InterfaceMember {
                    member: InterfaceMember::Method { .. },
                    ..
                }
            )
    )
}

pub(crate) fn entry_signature(
    model: &SemanticModel,
    entry: &DeclEntry<'_>,
    symbol: Option<SymbolId>,
    source: &str,
) -> Option<String> {
    match &entry.kind {
        DeclKind::Function(decl) => {
            let namespace = if entry.owner.kind == OwnerKind::Namespace {
                Some(entry.owner.name.as_str())
            } else {
                None
            };
            let keys = symbol
                .map(|symbol| model.effects().requirements_of(symbol))
                .unwrap_or(&[]);
            let inject_lines = model.callable_inject_annotation_lines(keys);
            let forward_params = symbol
                .and_then(|symbol| model.type_of_symbol(symbol))
                .map(|ty| model.callable_forward_param_indices(ty, None))
                .unwrap_or_default();
            let throws_lines = model.inferred_throws_annotation_lines(decl.span);
            Some(format::function_signature(
                decl,
                &entry.name,
                namespace,
                source,
                inferred_return_text(model, decl.span, decl.is_async).as_deref(),
                &inject_lines,
                &throws_lines,
                &forward_params,
            ))
        }
        DeclKind::Class(decl) => Some(format::class_signature(decl, source)),
        DeclKind::Interface(decl) => Some(format::interface_signature(decl, source)),
        DeclKind::Effect(decl) => Some(format::effect_signature(decl, source)),
        DeclKind::EffectOperation { owner, operation } => Some(format::effect_operation_signature(
            &owner.name.name,
            operation,
            source,
        )),
        DeclKind::ResumeBinding => {
            let ty = symbol.and_then(|symbol| symbol_type_text(model, Some(symbol)));
            Some(match ty {
                Some(ty_text) => format!("(parameter) {}: {ty_text}", entry.name),
                None => format!("(parameter) {}", entry.name),
            })
        }
        DeclKind::Enum(decl) => Some(format::enum_signature(decl, source)),
        DeclKind::EnumMember { owner, member } => Some(format::enum_member_signature(
            &owner.name.name,
            *member,
            source,
        )),
        DeclKind::TypeAlias(alias) => {
            if alias.type_params.is_empty() {
                if let Some(resolved) =
                    symbol.and_then(|symbol| model.resolve_type_alias_display(symbol))
                {
                    return Some(format!("type {} = {resolved}", alias.name.name));
                }
            }
            Some(format::type_alias_signature(alias, source))
        }
        DeclKind::TypeBlock(decl) => Some(format::type_block_signature(decl, source)),
        DeclKind::Variable {
            kind,
            is_top_level,
            ty,
            ..
        } => {
            let ty_text = ty
                .map(|ty| format::type_text(ty, source))
                .or_else(|| symbol_type_text(model, symbol));
            Some(format::variable_signature(
                *kind,
                *is_top_level,
                &entry.name,
                ty_text.as_deref(),
            ))
        }
        DeclKind::Parameter { param } => {
            let ty_text = param
                .ty
                .as_ref()
                .map(|ty| format::type_text(ty, source))
                .or_else(|| symbol_type_text(model, symbol));
            Some(format::parameter_signature(
                param,
                ty_text.as_deref(),
                source,
            ))
        }
        DeclKind::PatternBinding {
            is_mutable,
            is_catch_param,
            is_match_param: _,
            ty,
        } => {
            let ty_text = ty
                .map(|ty| format::type_text(ty, source))
                .or_else(|| symbol_type_text(model, symbol));
            if *is_catch_param {
                Some(match ty_text {
                    Some(ty_text) => format!("(parameter) {}: {ty_text}", entry.name),
                    None => format!("(parameter) {}", entry.name),
                })
            } else {
                Some(format::pattern_binding_signature(
                    *is_mutable,
                    &entry.name,
                    ty_text.as_deref(),
                ))
            }
        }
        DeclKind::TypeParameter {
            param,
            owner_display,
        } => Some(format::type_parameter_signature(
            param,
            owner_display,
            source,
        )),
        DeclKind::Namespace(decl) => Some(format::namespace_signature(decl)),
        DeclKind::Annotation(decl) => Some(format::annotation_signature(decl, source)),
        DeclKind::Macro(decl) => Some(format::macro_signature(
            decl,
            source,
            inferred_return_text(model, decl.span, decl.is_async).as_deref(),
        )),
        DeclKind::ClassMember { owner, member } => {
            let owner_name = owner.name.as_ref()?.name.as_str();
            let has_setter = owner.members.iter().any(|other| {
                matches!(other, ClassMember::Setter { name, .. } if name.name == entry.name)
            });
            let is_readonly = match member {
                ClassMember::Field { is_readonly, .. } => *is_readonly,
                ClassMember::Getter { .. } => !has_setter,
                _ => false,
            };
            let fallback = symbol_type_text(model, symbol);
            let owner_symbol = owner
                .name
                .as_ref()
                .and_then(|name| model.analysis().span_refs.get(&name.span).copied());
            let (inject_lines, forward_params) = match member {
                ClassMember::Method { name, .. } => {
                    // Resolve the overload selected by this declaration rather
                    // than the merged member type, which unions the inject
                    // parameters of every overload.
                    let overload = class_method_overload_index(owner, member);
                    let ty = owner_symbol
                        .and_then(|owner| model.registry().class(owner))
                        .and_then(|info| info.members.get(&name.name))
                        .and_then(|member| match overload {
                            Some(index) => member.overloads.get(index).map(|sig| sig.ty),
                            None => Some(member.ty),
                        });
                    let keys = symbol
                        .map(|symbol| model.effects().requirements_of(symbol))
                        .unwrap_or(&[]);
                    let inject_lines = model.callable_inject_annotation_lines(keys);
                    let forward = ty
                        .map(|ty| model.callable_forward_param_indices(ty, None))
                        .unwrap_or_default();
                    (inject_lines, forward)
                }
                ClassMember::Getter { name, .. } => (
                    owner_symbol
                        .map(|symbol| {
                            model.inject_annotation_lines(model.effects().accessor_requirements_of(
                                symbol,
                                &name.name,
                                AccessorKind::Getter,
                            ))
                        })
                        .unwrap_or_default(),
                    Vec::new(),
                ),
                ClassMember::Setter { name, .. } => (
                    owner_symbol
                        .map(|symbol| {
                            model.inject_annotation_lines(model.effects().accessor_requirements_of(
                                symbol,
                                &name.name,
                                AccessorKind::Setter,
                            ))
                        })
                        .unwrap_or_default(),
                    Vec::new(),
                ),
                ClassMember::Constructor { params, .. } => {
                    let keys = owner_symbol
                        .map(|symbol| model.effects().class_requirements_of(symbol))
                        .unwrap_or(&[]);
                    // Each constructor overload has its own forward parameter
                    // set; never union them across the constructor list.
                    let overload = constructor_overload_index(owner, member);
                    let forward = owner_symbol
                        .and_then(|symbol| model.registry().class(symbol))
                        .and_then(|info| info.constructors.get(overload.unwrap_or(0)))
                        .map(|constructor| {
                            let mut forward = constructor.inject_params.clone();
                            forward.extend(constructor.throws_params.iter().copied());
                            forward
                        })
                        .unwrap_or_default();
                    let _ = params;
                    (model.inject_annotation_lines(keys), forward)
                }
                _ => (Vec::new(), Vec::new()),
            };
            let throws_lines = match member {
                ClassMember::Method { span, .. }
                | ClassMember::Getter { span, .. }
                | ClassMember::Setter { span, .. }
                | ClassMember::Constructor { span, .. } => {
                    model.inferred_throws_annotation_lines(*span)
                }
                _ => Vec::new(),
            };
            format::class_member_signature(
                owner_name,
                member,
                source,
                &format::ClassMemberDisplay {
                    is_readonly,
                    fallback_type: fallback.as_deref(),
                    inferred_return: inferred_return_text_for_member(model, member).as_deref(),
                    inject_lines: &inject_lines,
                    throws_lines: &throws_lines,
                    forward_params: &forward_params,
                },
            )
        }
        DeclKind::InterfaceMember { owner, member } => {
            let owner_name = owner.name.name.as_str();
            let has_setter = owner.members.iter().any(|other| {
                matches!(other, InterfaceMember::Setter { name, .. } if name.name == entry.name)
            });
            let is_readonly = match member {
                InterfaceMember::Field { is_readonly, .. } => *is_readonly,
                InterfaceMember::Getter { .. } => !has_setter,
                _ => false,
            };
            let owner_symbol = model.analysis().span_refs.get(&owner.name.span).copied();
            let (inject_lines, forward_params) = match member {
                InterfaceMember::Method { name, .. } => {
                    let overload = interface_method_overload_index(owner, member);
                    let ty = owner_symbol
                        .and_then(|owner| model.registry().interface(owner))
                        .and_then(|info| info.members.get(&name.name))
                        .and_then(|member| match overload {
                            Some(index) => member.overloads.get(index).map(|sig| sig.ty),
                            None => Some(member.ty),
                        });
                    let keys = symbol
                        .map(|symbol| model.effects().requirements_of(symbol))
                        .unwrap_or(&[]);
                    let inject_lines = model.callable_inject_annotation_lines(keys);
                    let forward = ty
                        .map(|ty| model.callable_forward_param_indices(ty, None))
                        .unwrap_or_default();
                    (inject_lines, forward)
                }
                InterfaceMember::Getter { name, .. } => (
                    owner_symbol
                        .map(|symbol| {
                            model.inject_annotation_lines(model.effects().accessor_requirements_of(
                                symbol,
                                &name.name,
                                AccessorKind::Getter,
                            ))
                        })
                        .unwrap_or_default(),
                    Vec::new(),
                ),
                InterfaceMember::Setter { name, .. } => (
                    owner_symbol
                        .map(|symbol| {
                            model.inject_annotation_lines(model.effects().accessor_requirements_of(
                                symbol,
                                &name.name,
                                AccessorKind::Setter,
                            ))
                        })
                        .unwrap_or_default(),
                    Vec::new(),
                ),
                _ => (Vec::new(), Vec::new()),
            };
            let throws_lines = match member {
                InterfaceMember::Method { span, .. }
                | InterfaceMember::Getter { span, .. }
                | InterfaceMember::Setter { span, .. } => {
                    model.inferred_throws_annotation_lines(*span)
                }
                _ => Vec::new(),
            };
            format::interface_member_signature(
                owner_name,
                member,
                source,
                is_readonly,
                &inject_lines,
                &throws_lines,
                &forward_params,
            )
        }
    }
}

/// Renders a declaration for use as an annotation invocation signature.
///
/// Macros receive an implicit first `declaration` parameter from the
/// compiler. Source callers of `@Macro(...)` only write the remaining
/// parameters, so both the displayed label and parameter metadata omit it.
pub(crate) fn entry_annotation_signature(
    model: &SemanticModel,
    entry: &DeclEntry<'_>,
    symbol: Option<SymbolId>,
    source: &str,
) -> Option<String> {
    match &entry.kind {
        DeclKind::Macro(decl) => {
            let params = decl.params.get(1..).unwrap_or(&[]);
            Some(format::macro_signature_with_params(
                decl,
                params,
                source,
                inferred_return_text(model, decl.span, decl.is_async).as_deref(),
            ))
        }
        _ => entry_signature(model, entry, symbol, source),
    }
}

/// Formats a declared class/interface method for a completion item detail.
///
/// Unlike [`entry_signature`], completion details omit the hover-only
/// `(method) Owner.` prefix and use `static` to distinguish static methods.
pub(crate) fn completion_method_signature(
    model: &SemanticModel,
    entry: &DeclEntry<'_>,
    is_static: bool,
    source: &str,
    symbol: Option<SymbolId>,
) -> Option<String> {
    match &entry.kind {
        DeclKind::ClassMember {
            owner,
            member:
                member @ ClassMember::Method {
                    annotations,
                    name,
                    type_params,
                    params,
                    return_type,
                    with_effects,
                    is_async,
                    ..
                },
            ..
        } => {
            let inferred = inferred_return_text_for_member(model, member);
            let (inject_lines, forward_params) = symbol
                .map(|symbol| {
                    let owner_symbol = model
                        .analysis()
                        .span_refs
                        .get(
                            &owner
                                .name
                                .as_ref()
                                .map(|name| name.span)
                                .unwrap_or(owner.span),
                        )
                        .copied();
                    let ty = owner_symbol
                        .and_then(|owner| model.registry().class(owner))
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| member.ty);
                    (
                        model.callable_inject_annotation_lines(
                            model.effects().requirements_of(symbol),
                        ),
                        ty.map(|ty| model.callable_forward_param_indices(ty, None))
                            .unwrap_or_default(),
                    )
                })
                .unwrap_or_default();
            let throws_lines = match member {
                ClassMember::Method { span, .. } => model.inferred_throws_annotation_lines(*span),
                _ => Vec::new(),
            };
            let prefix = format::declaration_annotation_prefix(
                annotations,
                source,
                &inject_lines,
                &throws_lines,
            );
            let _ = params;
            Some(format::completion_method_signature(
                &name.name,
                type_params,
                params,
                format::ReturnDisplay {
                    return_type: return_type.as_ref(),
                    is_async: *is_async,
                    inferred: inferred.as_deref(),
                    with_effects,
                },
                is_static,
                source,
                &prefix,
                &forward_params,
            ))
        }
        DeclKind::InterfaceMember {
            owner,
            member:
                InterfaceMember::Method {
                    annotations,
                    name,
                    type_params,
                    params,
                    return_type,
                    with_effects,
                    span,
                    ..
                },
            ..
        } => {
            let (inject_lines, forward_params) = symbol
                .map(|symbol| {
                    let owner_symbol = model.analysis().span_refs.get(&owner.name.span).copied();
                    let ty = owner_symbol
                        .and_then(|owner| model.registry().interface(owner))
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| member.ty);
                    (
                        model.callable_inject_annotation_lines(
                            model.effects().requirements_of(symbol),
                        ),
                        ty.map(|ty| model.callable_forward_param_indices(ty, None))
                            .unwrap_or_default(),
                    )
                })
                .unwrap_or_default();
            let throws_lines = model.inferred_throws_annotation_lines(*span);
            let prefix = format::declaration_annotation_prefix(
                annotations,
                source,
                &inject_lines,
                &throws_lines,
            );
            let _ = params;
            Some(format::completion_method_signature(
                &name.name,
                type_params,
                params,
                format::ReturnDisplay {
                    return_type: return_type.as_ref(),
                    is_async: false,
                    inferred: None,
                    with_effects,
                },
                is_static,
                source,
                &prefix,
                &forward_params,
            ))
        }
        _ => None,
    }
}

/// Position of `member` among the same-named method overloads declared by
/// `class`, matching the order stored in `MemberSig::overloads`.
fn class_method_overload_index(class: &ClassDeclaration, member: &ClassMember) -> Option<usize> {
    let ClassMember::Method { name, .. } = member else {
        return None;
    };
    class
        .members
        .iter()
        .filter(|other| {
            matches!(other, ClassMember::Method { name: other_name, .. } if other_name.name == name.name)
        })
        .position(|other| std::ptr::eq(other, member))
}

fn interface_method_overload_index(
    interface: &InterfaceDeclaration,
    member: &InterfaceMember,
) -> Option<usize> {
    let InterfaceMember::Method { name, .. } = member else {
        return None;
    };
    interface
        .members
        .iter()
        .filter(|other| {
            matches!(other, InterfaceMember::Method { name: other_name, .. } if other_name.name == name.name)
        })
        .position(|other| std::ptr::eq(other, member))
}

/// Position of `member` among the class's constructor overloads, matching the
/// order stored in `ClassInfo::constructors`.
fn constructor_overload_index(class: &ClassDeclaration, member: &ClassMember) -> Option<usize> {
    if !matches!(member, ClassMember::Constructor { .. }) {
        return None;
    }
    class
        .members
        .iter()
        .filter(|other| matches!(other, ClassMember::Constructor { .. }))
        .position(|other| std::ptr::eq(other, member))
}

pub(super) fn overload_total(index: &ModuleIndex<'_>, entry: &DeclEntry<'_>) -> usize {
    match &entry.kind {
        DeclKind::Function(_) => index.function_overload_count(entry),
        DeclKind::ClassMember {
            owner,
            member: ClassMember::Method { .. },
        } => count_member_methods(
            owner.members.iter().filter_map(|member| match member {
                ClassMember::Method { name, .. } => Some(name.name.as_str()),
                _ => None,
            }),
            &entry.name,
        ),
        DeclKind::InterfaceMember {
            owner,
            member: InterfaceMember::Method { .. },
        } => count_member_methods(
            owner.members.iter().filter_map(|member| match member {
                InterfaceMember::Method { name, .. } => Some(name.name.as_str()),
                _ => None,
            }),
            &entry.name,
        ),
        _ => 1,
    }
}

fn count_member_methods<'a>(names: impl Iterator<Item = &'a str>, target: &str) -> usize {
    names.filter(|name| *name == target).count().max(1)
}

fn symbol_type_text(model: &SemanticModel, symbol: Option<SymbolId>) -> Option<String> {
    let symbol = symbol?;
    let ty = model.type_of_symbol(symbol)?;
    Some(model.display_type(ty))
}

fn inferred_return_text(
    model: &SemanticModel,
    span: tsp_diagnostics::Span,
    is_async: bool,
) -> Option<String> {
    let ty = model.body_return_type(span)?;
    if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR) {
        return None;
    }
    if is_async {
        if let Type::Nominal { symbol, args } = model.types().get(ty) {
            if model.world().well_known().is_promise(*symbol)
                && args.len() == 2
                && args[1] == TypeId::NEVER
            {
                return Some(format!("Promise<{}>", model.display_type(args[0])));
            }
        }
    }
    Some(model.display_type(ty))
}

fn inferred_return_text_for_member(model: &SemanticModel, member: &ClassMember) -> Option<String> {
    let (span, is_async) = match member {
        ClassMember::Method { span, is_async, .. } => (*span, *is_async),
        ClassMember::Getter { span, .. }
        | ClassMember::Setter { span, .. }
        | ClassMember::Constructor { span, .. } => (*span, false),
        ClassMember::Field { .. } | ClassMember::StaticBlock { .. } => return None,
    };
    inferred_return_text(model, span, is_async)
}
