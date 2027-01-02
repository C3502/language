//! Class and interface member emission.

use tsp_sema::effects::AccessorKind;
use tsp_sema::ty::CapabilityKey;
use tsp_sema::SymbolId;
use tsp_syntax::ast::{ClassMember, InterfaceMember};

use super::names::{has_inject_annotation, has_throws_annotation};
use super::Emitter;
use crate::render::{access_prefix, emit_member_prefix};

pub(super) struct ClassMemberEmitContext<'a, 'b> {
    pub(super) owner: Option<SymbolId>,
    pub(super) constructor_injects: &'a [CapabilityKey],
    pub(super) method_overload: Option<usize>,
    pub(super) constructor_index: &'a mut usize,
    pub(super) indent: &'a str,
    pub(super) out: &'b mut String,
}

impl Emitter<'_> {
    pub(super) fn emit_class_member(
        &mut self,
        member: &ClassMember,
        context: ClassMemberEmitContext<'_, '_>,
    ) -> Result<(), String> {
        let ClassMemberEmitContext {
            owner,
            constructor_injects,
            method_overload,
            constructor_index,
            indent,
            out,
        } = context;
        match member {
            ClassMember::StaticBlock { .. } => {}
            ClassMember::Field {
                annotations,
                access,
                is_static,
                is_abstract,
                is_readonly,
                name,
                is_optional,
                ty,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, *is_readonly);
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(": ");
                out.push_str(&self.field_type(name.span, ty.as_ref(), *span));
                out.push_str(";\n");
            }
            ClassMember::Method {
                annotations,
                access,
                is_static,
                is_abstract,
                is_async,
                is_generator,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                let mut forward = Vec::new();
                if let Some(owner) = owner {
                    let indices = self
                        .model
                        .registry()
                        .class(owner)
                        .and_then(|info| info.members.get(&name.name))
                        .and_then(|member| {
                            method_overload.and_then(|index| member.overloads.get(index))
                        })
                        .map(|signature| {
                            self.model
                                .callable_forward_param_indices(signature.ty, None)
                        })
                        .unwrap_or_default();
                    forward = self.needed_forward_indices(params, &indices);
                }
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(symbol) = self.model.analysis().span_refs.get(&name.span).copied() {
                        let keys = self.model.effects().requirements_of(symbol).to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                if *is_async {
                    out.push_str("async ");
                }
                if *is_generator {
                    out.push('*');
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params_with_forward(params, &forward));
                let inferred = self.inferred_return_type(return_type.as_ref(), *span);
                out.push_str(&self.render_return_type(
                    return_type.as_ref(),
                    inferred.as_deref(),
                    true,
                ));
                if let Some(owner) = owner {
                    out.push_str(&self.row_var_suffix_for_member(
                        owner,
                        false,
                        &name.name,
                        method_overload,
                    ));
                }
                out.push_str(";\n");
            }
            ClassMember::Getter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Getter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                out.push_str("get ");
                out.push_str(&name.name);
                out.push_str("()");
                let inferred = self.inferred_return_type(return_type.as_ref(), *span);
                out.push_str(&self.render_return_type(
                    return_type.as_ref(),
                    inferred.as_deref(),
                    false,
                ));
                out.push_str(";\n");
            }
            ClassMember::Setter {
                annotations,
                access,
                is_static,
                is_abstract,
                name,
                param,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Setter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                emit_member_prefix(out, *access, *is_static, *is_abstract, false);
                out.push_str("set ");
                out.push_str(&name.name);
                out.push('(');
                out.push_str(&self.render_parameter(param));
                out.push_str(");\n");
            }
            ClassMember::Constructor {
                annotations,
                access,
                type_params,
                params,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                let declared_by_constructor: Vec<CapabilityKey> = owner
                    .and_then(|owner| {
                        self.model
                            .registry()
                            .class(owner)
                            .and_then(|info| info.constructors.get(*constructor_index))
                    })
                    .map(|constructor| constructor.injects.clone())
                    .unwrap_or_default();
                let forward = {
                    let mut indices = owner
                        .and_then(|owner| {
                            self.model
                                .registry()
                                .class(owner)
                                .and_then(|info| info.constructors.get(*constructor_index))
                        })
                        .map(|constructor| constructor.inject_params.clone())
                        .unwrap_or_default();
                    if let Some(constructor) = owner.and_then(|owner| {
                        self.model
                            .registry()
                            .class(owner)
                            .and_then(|info| info.constructors.get(*constructor_index))
                    }) {
                        indices.extend(constructor.throws_params.iter().copied());
                    }
                    self.needed_forward_indices(params, &indices)
                };
                let missing: Vec<CapabilityKey> = constructor_injects
                    .iter()
                    .filter(|key| !declared_by_constructor.contains(*key))
                    .cloned()
                    .collect();
                self.emit_synthesized_injects(&missing, indent, out);
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                *constructor_index += 1;
                out.push_str(indent);
                if let Some(access) = access {
                    out.push_str(access_prefix(*access));
                }
                out.push_str("constructor");
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params_with_forward(params, &forward));
                out.push_str(";\n");
            }
        }
        Ok(())
    }

    pub(super) fn emit_interface_member(
        &mut self,
        member: &InterfaceMember,
        owner: Option<SymbolId>,
        method_overload: Option<usize>,
        call_signature: Option<usize>,
        indent: &str,
        out: &mut String,
    ) {
        match member {
            InterfaceMember::Field {
                annotations,
                is_readonly,
                name,
                is_optional,
                ty,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                if *is_readonly {
                    out.push_str("readonly ");
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(": ");
                out.push_str(&self.slice(ty.span));
                out.push_str(";\n");
            }
            InterfaceMember::Method {
                annotations,
                is_default,
                name,
                is_optional,
                type_params,
                params,
                return_type,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                let mut forward = Vec::new();
                if let Some(owner) = owner {
                    let indices = self
                        .model
                        .registry()
                        .interface(owner)
                        .and_then(|info| info.members.get(&name.name))
                        .and_then(|member| {
                            method_overload.and_then(|index| member.overloads.get(index))
                        })
                        .map(|signature| {
                            self.model
                                .callable_forward_param_indices(signature.ty, None)
                        })
                        .unwrap_or_default();
                    forward = self.needed_forward_indices(params, &indices);
                }
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(symbol) = self.model.analysis().span_refs.get(&name.span).copied() {
                        let keys = self.model.effects().requirements_of(symbol).to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params_with_forward(params, &forward));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                if let Some(owner) = owner {
                    out.push_str(&self.row_var_suffix_for_member(
                        owner,
                        true,
                        &name.name,
                        method_overload,
                    ));
                }
                out.push_str(";\n");
            }
            InterfaceMember::Getter {
                annotations,
                is_default,
                name,
                return_type,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Getter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str("get ");
                out.push_str(&name.name);
                out.push_str("()");
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
            InterfaceMember::Setter {
                annotations,
                is_default,
                name,
                param,
                body,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                if !has_inject_annotation(self.model, annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Setter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
                }
                if !has_throws_annotation(self.model, annotations) {
                    self.emit_synthesized_throws(*span, indent, out);
                }
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str("set ");
                out.push_str(&name.name);
                out.push('(');
                out.push_str(&self.render_parameter(param));
                out.push_str(");\n");
            }
            InterfaceMember::CallSignature {
                annotations,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                if let (Some(owner), Some(index)) = (owner, call_signature) {
                    out.push_str(&self.row_var_suffix_for_call_signature(owner, index));
                }
                out.push_str(";\n");
            }
            InterfaceMember::ConstructSignature {
                annotations,
                type_params,
                params,
                return_type,
                span,
                ..
            } => {
                self.emit_doc_comment(span.start, indent, out);
                self.emit_annotations(annotations, indent, out);
                out.push_str(indent);
                out.push_str("new");
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
                out.push_str(";\n");
            }
        }
    }
}
