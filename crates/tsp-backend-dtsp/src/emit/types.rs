//! Inferred type symbol tracking and type declaration emission.

use std::collections::BTreeSet;

use tsp_diagnostics::Span;
use tsp_sema::ty::{Type, TypeArena, TypeId};
use tsp_sema::SymbolId;
use tsp_syntax::ast::{
    Annotation, AnnotationDeclaration, BindingPattern, EnumBody, EnumDeclaration, TypeAliasStmt,
    TypeDeclaration, TypeNode,
};

use super::Emitter;
use crate::render::{
    annotation_constructor_start, child_indent, render_constant_enum_member,
    render_tagged_enum_member, type_block_item_span,
};

impl Emitter<'_> {
    /// Records every named type referenced by compiler-synthesized type text
    /// so the emitter can add the imports the generated `.d.tsp` needs.
    pub(crate) fn record_inferred_type(&mut self, ty: TypeId) {
        let mut seen = BTreeSet::new();
        collect_type_symbols(
            self.model.types(),
            ty,
            &mut self.inferred_type_symbols,
            &mut seen,
        );
    }

    pub(super) fn inferred_binding_type(&mut self, pattern: &BindingPattern) -> Option<String> {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let symbol = self.model.analysis().span_refs.get(&name.span).copied()?;
                let ty = self.model.type_of_symbol(symbol)?;
                self.record_inferred_type(ty);
                Some(self.model.display_type(ty))
            }
            BindingPattern::Array { .. } => None,
        }
    }

    /// Returns the inferred return type text when the declaration omitted an
    /// explicit return type, recording its referenced symbols for import
    /// synthesis.
    pub(super) fn inferred_return_type(
        &mut self,
        explicit: Option<&TypeNode>,
        span: Span,
    ) -> Option<String> {
        if explicit.is_some() {
            return None;
        }
        let ty = self.model.body_return_type(span)?;
        self.record_inferred_type(ty);
        Some(self.model.display_type(ty))
    }

    pub(super) fn emit_enum(
        &mut self,
        enumeration: &EnumDeclaration,
        top_level: bool,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(enumeration.span.start, indent, out);
        self.emit_annotations(&enumeration.annotations, indent, out);
        if top_level {
            self.emit_implementation_annotation(None, indent, out);
        }
        out.push_str(indent);
        if enumeration.is_export {
            out.push_str("export ");
        }
        out.push_str("enum ");
        out.push_str(&enumeration.name.name);
        out.push_str(&self.render_type_params(&enumeration.type_params));
        out.push_str(" {\n");
        let member_indent = child_indent(indent);
        match &enumeration.body {
            EnumBody::Constant(members) => {
                for (index, member) in members.iter().enumerate() {
                    self.emit_doc_comment(member.span.start, &member_indent, out);
                    out.push_str(&member_indent);
                    out.push_str(&render_constant_enum_member(member));
                    if index + 1 < members.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
            }
            EnumBody::Tagged(members) => {
                for (index, member) in members.iter().enumerate() {
                    self.emit_doc_comment(member.span.start, &member_indent, out);
                    out.push_str(&member_indent);
                    out.push_str(&render_tagged_enum_member(member, self));
                    if index + 1 < members.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
            }
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_type_block(
        &self,
        declaration: &TypeDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(declaration.span.start, indent, out);
        self.emit_annotations(&declaration.annotations, indent, out);
        out.push_str(indent);
        if declaration.is_export {
            out.push_str("export ");
        }
        out.push_str("type ");
        out.push_str(&declaration.name.name);
        out.push_str(&self.render_type_params(&declaration.type_params));
        if let Some(ty) = &declaration.ty {
            out.push_str(": ");
            out.push_str(&self.slice(ty.span));
        }
        out.push_str(" {\n");
        let item_indent = child_indent(indent);
        for item in &declaration.block.items {
            let span = type_block_item_span(item);
            self.emit_doc_comment(span.start, &item_indent, out);
            out.push_str(&item_indent);
            out.push_str(&self.slice(span));
            out.push_str(";\n");
        }
        out.push_str(indent);
        out.push_str("}\n\n");
    }

    pub(super) fn emit_type_alias(
        &self,
        alias: &TypeAliasStmt,
        annotations: &[Annotation],
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(alias.span.start, indent, out);
        self.emit_annotations(annotations, indent, out);
        out.push_str(indent);
        if alias.is_export {
            out.push_str("export ");
        }
        out.push_str("type ");
        out.push_str(&alias.name.name);
        out.push_str(&self.render_type_params(&alias.type_params));
        out.push_str(" = ");
        out.push_str(&self.slice(alias.ty.span));
        out.push_str(";\n\n");
    }

    pub(super) fn emit_annotation(
        &self,
        annotation: &AnnotationDeclaration,
        indent: &str,
        out: &mut String,
    ) {
        self.emit_doc_comment(annotation.span.start, indent, out);
        self.emit_annotations(&annotation.annotations, indent, out);
        out.push_str(indent);
        if annotation.is_export {
            out.push_str("export ");
        }
        out.push_str("annotation ");
        out.push_str(&annotation.name.name);
        out.push_str(" {");
        if let Some(params) = &annotation.constructor_params {
            let member_indent = child_indent(indent);
            out.push('\n');
            if let Some(start) = annotation_constructor_start(self.source, annotation) {
                self.emit_doc_comment(start, &member_indent, out);
            }
            out.push_str(&member_indent);
            out.push_str("constructor");
            out.push_str(&self.render_params(params));
            out.push_str(";\n");
            out.push_str(indent);
        }
        out.push_str("}\n\n");
    }
}

/// Walks a type in the arena and inserts every named symbol it mentions,
/// including generic arguments, callable parameters/returns/throws/injects,
/// tuple elements, union/intersection members, and overload signatures.
fn collect_type_symbols(
    arena: &TypeArena,
    ty: TypeId,
    out: &mut BTreeSet<SymbolId>,
    seen: &mut BTreeSet<TypeId>,
) {
    if !seen.insert(ty) {
        return;
    }
    match arena.get(ty) {
        Type::Nominal { symbol, args } => {
            out.insert(*symbol);
            for arg in args {
                collect_type_symbols(arena, *arg, out, seen);
            }
        }
        Type::Tuple { elements, .. } => {
            for element in elements {
                collect_type_symbols(arena, element.ty, out, seen);
            }
        }
        Type::Union(members) | Type::Intersection(members) | Type::OverloadSet(members) => {
            for member in members {
                collect_type_symbols(arena, *member, out, seen);
            }
        }
        Type::Callable(callable) => {
            for param in &callable.params {
                collect_type_symbols(arena, param.ty, out, seen);
            }
            collect_type_symbols(arena, callable.return_type, out, seen);
            collect_type_symbols(arena, callable.throws, out, seen);
            for key in &callable.injects {
                collect_type_symbols(arena, key.ty, out, seen);
            }
        }
        Type::Namespace(symbol) | Type::ConstructorOf(symbol) => {
            out.insert(*symbol);
        }
        Type::Error
        | Type::Unknown
        | Type::Never
        | Type::Void
        | Type::Null
        | Type::Undefined
        | Type::This
        | Type::Literal(_)
        | Type::TypeParam { .. } => {}
    }
}
