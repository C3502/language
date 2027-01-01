//! Class and interface member emission.

use tsp_sema::effects::AccessorKind;
use tsp_sema::ty::CapabilityKey;
use tsp_sema::SymbolId;
use tsp_syntax::ast::{ClassMember, InterfaceMember};

use super::names::has_inject_annotation;
use super::Emitter;
use crate::render::{access_prefix, emit_member_prefix};

impl Emitter<'_> {
    pub(super) fn emit_class_member(
        &mut self,
        member: &ClassMember,
        owner: Option<SymbolId>,
        constructor_injects: &[CapabilityKey],
        constructor_index: &mut usize,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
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
                if !has_inject_annotation(annotations) {
                    if let Some(symbol) = self.model.analysis().span_refs.get(&name.span).copied() {
                        let keys = self.model.effects().requirements_of(symbol).to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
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
                out.push_str(&self.render_params(params));
                let inferred = self.inferred_return_type(return_type.as_ref(), *span);
                out.push_str(&self.render_return_type(
                    return_type.as_ref(),
                    inferred.as_deref(),
                    true,
                ));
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
                if !has_inject_annotation(annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Getter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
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
                if !has_inject_annotation(annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Setter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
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
                let missing: Vec<CapabilityKey> = constructor_injects
                    .iter()
                    .filter(|key| !declared_by_constructor.contains(*key))
                    .cloned()
                    .collect();
                self.emit_synthesized_injects(&missing, indent, out);
                *constructor_index += 1;
                out.push_str(indent);
                if let Some(access) = access {
                    out.push_str(access_prefix(*access));
                }
                out.push_str("constructor");
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(";\n");
            }
        }
        Ok(())
    }

    pub(super) fn emit_interface_member(
        &mut self,
        member: &InterfaceMember,
        owner: Option<SymbolId>,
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
                out.push_str(indent);
                if *is_default || body.is_some() {
                    out.push_str("default ");
                }
                out.push_str(&name.name);
                if *is_optional {
                    out.push('?');
                }
                out.push_str(&self.render_type_params(type_params));
                out.push_str(&self.render_params(params));
                out.push_str(&self.render_return_type(return_type.as_ref(), None, false));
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
                if !has_inject_annotation(annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Getter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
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
                if !has_inject_annotation(annotations) {
                    if let Some(owner) = owner {
                        let keys = self
                            .model
                            .effects()
                            .accessor_requirements_of(owner, &name.name, AccessorKind::Setter)
                            .to_vec();
                        self.emit_synthesized_injects(&keys, indent, out);
                    }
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
