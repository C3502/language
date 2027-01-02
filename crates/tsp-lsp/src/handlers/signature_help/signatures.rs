//! Signature collection for resolved calls, methods, and constructors.
//!
//! Each overload becomes one [`SignatureInfo`]. Declarations are re-rendered
//! through the shared hover formatter, and JSDoc `@param` tags are attached
//! to their matching parameters.

use tsp_sema::ty::Type;
use tsp_sema::{SemanticModel, SymbolId};
use tsp_syntax::ast::{BindingPattern, ClassMember, InterfaceMember, Parameter};

use crate::handlers::ast_index::{DeclEntry, DeclKind, ModuleIndex, ModuleIndexCache, OwnerKind};
use crate::handlers::format;
use crate::handlers::jsdoc::{self, DocComment};
use crate::handlers::members::{self, ResolvedDecl};

/// Documentation attached to one rendered parameter.
pub(super) struct ParamInfo {
    pub(super) name: String,
    pub(super) label: String,
    pub(super) documentation: Option<String>,
}

/// One rendered overload alongside parameter arity metadata.
pub(super) struct SignatureInfo {
    pub(super) label: String,
    pub(super) documentation: Option<String>,
    pub(super) parameters: Vec<ParamInfo>,
    required: usize,
    variadic: bool,
}

impl SignatureInfo {
    pub(super) fn fits(&self, active: usize) -> bool {
        let provided = active.saturating_add(1);
        let arity = self.parameters.len().max(1);
        provided >= self.required && (self.variadic || active < arity)
    }

    pub(super) fn distance(&self, active: usize) -> usize {
        let provided = active.saturating_add(1);
        let arity = self.parameters.len().max(1);
        if provided < self.required {
            return self.required - provided;
        }
        if !self.variadic && active >= arity {
            return active - arity + 1;
        }
        0
    }

    pub(super) fn is_variadic(&self) -> bool {
        self.variadic
    }
}

/// Renders every overload of a free function or declared symbol.
pub(super) fn signatures_for_symbol(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
) -> Vec<SignatureInfo> {
    signatures_for_symbol_inner(model, cache, symbol, false)
}

/// Renders every overload of an annotation/macro invocation symbol.
///
/// Macro declarations carry a compiler-supplied first `declaration`
/// parameter. Annotation invocations (`@Macro(...)`) do not supply that
/// argument, so their signature and active parameter index omit it.
pub(super) fn signatures_for_annotation_symbol(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
) -> Vec<SignatureInfo> {
    signatures_for_symbol_inner(model, cache, symbol, true)
}

fn signatures_for_symbol_inner(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    symbol: SymbolId,
    annotation_invocation: bool,
) -> Vec<SignatureInfo> {
    let info = model.symbols().symbol(symbol);
    let module = model.modules().module(info.module);
    let Some(source) = model.sources().try_get(module.source_id).map(|s| s.text()) else {
        return Vec::new();
    };
    let index = cache.get(module.source_id, &module.ast);
    let Some(base) = index
        .decl_by_span(info.decl_span)
        .or_else(|| index.decl_at(info.decl_span.start))
    else {
        return Vec::new();
    };
    signatures_for_base(
        model,
        &index,
        base,
        source,
        Some(symbol),
        annotation_invocation,
    )
}

/// Finds method overloads on `owner`, walking supertypes as a fallback.
pub(super) fn signatures_for_method(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    owner: SymbolId,
    name: &str,
    depth: u32,
) -> Vec<SignatureInfo> {
    if depth > 8 {
        return Vec::new();
    }
    let info = model.symbols().symbol(owner);
    let module = model.modules().module(info.module);
    let Some(source) = model.sources().try_get(module.source_id).map(|s| s.text()) else {
        return Vec::new();
    };
    let index = cache.get(module.source_id, &module.ast);
    let Some(owner_entry) = index
        .decl_by_span(info.decl_span)
        .or_else(|| index.decl_at(info.decl_span.start))
    else {
        return Vec::new();
    };
    let owner_kind = match &owner_entry.kind {
        DeclKind::Class(_) => OwnerKind::Class,
        DeclKind::Interface(_) => OwnerKind::Interface,
        DeclKind::Enum(_) => OwnerKind::Enum,
        _ => return Vec::new(),
    };
    let signatures: Vec<SignatureInfo> = index
        .decls
        .iter()
        .filter(|entry| {
            entry.name == name
                && entry.owner.kind == owner_kind
                && entry.owner.name == owner_entry.name
                && matches!(
                    entry.kind,
                    DeclKind::ClassMember {
                        member: ClassMember::Method { .. },
                        ..
                    } | DeclKind::InterfaceMember {
                        member: InterfaceMember::Method { .. },
                        ..
                    }
                )
        })
        .filter_map(|entry| signature_from_entry(model, entry, source, None, false))
        .collect();
    if !signatures.is_empty() {
        return signatures;
    }
    for supertype in model.registry().supertypes(owner) {
        let found = match model.types().get(supertype) {
            Type::Nominal { symbol, .. }
            | Type::ConstructorOf(symbol)
            | Type::Namespace(symbol) => {
                signatures_for_method(model, cache, *symbol, name, depth + 1)
            }
            _ => Vec::new(),
        };
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Renders all constructor overloads of a class.
pub(super) fn signatures_for_constructor(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    class_symbol: SymbolId,
) -> Vec<SignatureInfo> {
    let info = model.symbols().symbol(class_symbol);
    let module = model.modules().module(info.module);
    let Some(source) = model.sources().try_get(module.source_id).map(|s| s.text()) else {
        return Vec::new();
    };
    let index = cache.get(module.source_id, &module.ast);
    let Some(entry) = index
        .decl_by_span(info.decl_span)
        .or_else(|| index.decl_at(info.decl_span.start))
    else {
        return Vec::new();
    };
    let DeclKind::Class(class) = &entry.kind else {
        return Vec::new();
    };
    let class_name = class
        .name
        .as_ref()
        .map(|name| name.name.as_str())
        .unwrap_or("class");
    let mut signatures = Vec::new();
    for member in &class.members {
        if let ClassMember::Constructor { params, span, .. } = member {
            let doc = jsdoc::extract(source, span.start);
            signatures.push(build_signature(
                format!(
                    "constructor {class_name}{}",
                    format::params_text(params, source)
                ),
                doc.as_ref(),
                params,
                source,
            ));
        }
    }
    if signatures.is_empty() {
        signatures.push(SignatureInfo {
            label: format!("constructor {class_name}()"),
            documentation: None,
            parameters: Vec::new(),
            required: 0,
            variadic: false,
        });
    }
    signatures
}

/// Renders signatures for a declaration resolved from a member access.
pub(super) fn signatures_for_resolved(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    target: &ResolvedDecl,
) -> Vec<SignatureInfo> {
    let Some(module) = model
        .modules()
        .iter()
        .find(|module| module.source_id == target.source_id)
    else {
        return Vec::new();
    };
    let Some(source) = model.sources().try_get(module.source_id).map(|s| s.text()) else {
        return Vec::new();
    };
    let index = cache.get(module.source_id, &module.ast);
    let Some(base) = index
        .decl_at(target.name_span.start)
        .or_else(|| index.decl_by_span(target.name_span))
    else {
        return Vec::new();
    };
    signatures_for_base(model, &index, base, source, None, false)
}

fn signatures_for_base(
    model: &SemanticModel,
    index: &ModuleIndex<'_>,
    base: &DeclEntry<'_>,
    source: &str,
    symbol: Option<SymbolId>,
    annotation_invocation: bool,
) -> Vec<SignatureInfo> {
    let entries: Vec<&DeclEntry<'_>> = match &base.kind {
        DeclKind::Function(_) => {
            let overload_nodes = symbol
                .map(|symbol| model.symbols().symbol(symbol).overloads.clone())
                .unwrap_or_default();
            if overload_nodes.is_empty() {
                vec![base]
            } else {
                index
                    .decls
                    .iter()
                    .filter(|entry| {
                        entry
                            .node
                            .is_some_and(|node| overload_nodes.contains(&node))
                    })
                    .collect()
            }
        }
        DeclKind::ClassMember {
            member: ClassMember::Method { is_static, .. },
            ..
        } => {
            let static_flag = *is_static;
            index
                .decls
                .iter()
                .filter(|entry| {
                    entry.name == base.name
                        && entry.owner.kind == base.owner.kind
                        && entry.owner.name == base.owner.name
                        && matches!(
                            entry.kind,
                            DeclKind::ClassMember {
                                member: ClassMember::Method {
                                    is_static: other_static,
                                    ..
                                },
                                ..
                            } if *other_static == static_flag
                        )
                })
                .collect()
        }
        DeclKind::InterfaceMember {
            member: InterfaceMember::Method { .. },
            ..
        } => index
            .decls
            .iter()
            .filter(|entry| {
                entry.name == base.name
                    && entry.owner.kind == base.owner.kind
                    && entry.owner.name == base.owner.name
                    && matches!(
                        entry.kind,
                        DeclKind::InterfaceMember {
                            member: InterfaceMember::Method { .. },
                            ..
                        }
                    )
            })
            .collect(),
        _ => vec![base],
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let entry_symbol = (entry.name_span == base.name_span)
                .then_some(symbol)
                .flatten();
            signature_from_entry(model, entry, source, entry_symbol, annotation_invocation)
        })
        .collect()
}

fn signature_from_entry(
    model: &SemanticModel,
    entry: &DeclEntry<'_>,
    source: &str,
    symbol: Option<SymbolId>,
    annotation_invocation: bool,
) -> Option<SignatureInfo> {
    let label = if annotation_invocation {
        members::entry_annotation_signature(model, entry, symbol, source)?
    } else {
        members::entry_signature(model, entry, symbol, source)?
    };
    let params: &[Parameter] = match &entry.kind {
        DeclKind::Function(function) => &function.params,
        DeclKind::Macro(declaration) => {
            if annotation_invocation {
                declaration.params.get(1..).unwrap_or(&[])
            } else {
                &declaration.params
            }
        }
        DeclKind::Annotation(declaration) => {
            declaration.constructor_params.as_deref().unwrap_or(&[])
        }
        DeclKind::ClassMember {
            member: ClassMember::Method { params, .. },
            ..
        } => params,
        DeclKind::InterfaceMember {
            member: InterfaceMember::Method { params, .. },
            ..
        } => params,
        _ => &[],
    };
    let doc = jsdoc::extract(source, entry.full_span.start);
    Some(build_signature(label, doc.as_ref(), params, source))
}

/// Renders a tagged enum variant's callable payload from the shared semantic
/// member descriptor. This keeps signature-help parameters identical to the
/// label and completion detail.
pub(super) fn signatures_for_member_summary(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    member: &tsp_sema::MemberSummary,
) -> Vec<SignatureInfo> {
    let label = members::member_detail(model, cache, member);
    let parameters = member
        .params
        .iter()
        .map(|param| {
            let rest = if param.is_rest { "..." } else { "" };
            let optional = if param.is_optional { "?" } else { "" };
            ParamInfo {
                name: param.name.clone(),
                label: format!(
                    "{rest}{}{optional}: {}",
                    param.name,
                    members::member_param_type(model, param)
                ),
                documentation: None,
            }
        })
        .collect::<Vec<_>>();
    let required = member
        .params
        .iter()
        .filter(|param| !param.is_optional && !param.is_rest)
        .count();
    let variadic = member.params.last().is_some_and(|param| param.is_rest);
    vec![SignatureInfo {
        label,
        documentation: None,
        parameters,
        required,
        variadic,
    }]
}

fn build_signature(
    label: String,
    doc: Option<&DocComment>,
    params: &[Parameter],
    source: &str,
) -> SignatureInfo {
    let parameters: Vec<ParamInfo> = params
        .iter()
        .map(|param| ParamInfo {
            name: match &param.pattern {
                BindingPattern::Ident { name, .. } => name.name.clone(),
                BindingPattern::Array { .. } => String::new(),
            },
            label: format::param_text(param, source),
            documentation: doc.and_then(|doc| param_documentation(doc, param)),
        })
        .collect();
    let required = params
        .iter()
        .filter(|param| !param.is_optional && !param.is_rest && param.default.is_none())
        .count();
    let variadic = params.last().is_some_and(|param| param.is_rest);
    let documentation = doc
        .map(DocComment::to_markdown)
        .filter(|text| !text.is_empty());
    SignatureInfo {
        label,
        documentation,
        parameters,
        required,
        variadic,
    }
}

fn param_documentation(doc: &DocComment, param: &Parameter) -> Option<String> {
    let name = match &param.pattern {
        BindingPattern::Ident { name, .. } => name.name.as_str(),
        BindingPattern::Array { .. } => return None,
    };
    let parts: Vec<&str> = doc
        .tags
        .iter()
        .filter(|tag| tag.tag == "param" && tag.name.as_deref() == Some(name))
        .map(|tag| tag.text.trim())
        .filter(|text| !text.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}
