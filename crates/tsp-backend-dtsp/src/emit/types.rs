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

/// Annotation lines for one synthesized callable signature.
/// Type-based contracts may be hoisted to the interface head; parameter-name
/// forwarding (`@Forward`) stays on the call signature where those
/// parameter names are in scope.
struct CallableAnnotations {
    head: Vec<String>,
    member: Vec<String>,
}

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
                Some(self.render_inferred_type(ty))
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
        Some(self.render_inferred_type(ty))
    }

    /// Renders an inferred semantic type as valid TSP. Inline callable types
    /// cannot be written in type position, so every callable is projected to
    /// a private function-signature interface instead.
    pub(crate) fn render_inferred_type(&mut self, ty: TypeId) -> String {
        self.record_inferred_type(ty);
        self.render_dtsp_type(ty)
    }

    fn render_dtsp_type(&mut self, ty: TypeId) -> String {
        let kind = self.model.types().get(ty).clone();
        match kind {
            Type::Callable(_) => self.synthesize_callable_interface(ty),
            Type::OverloadSet(signatures)
                if signatures.iter().all(|signature| {
                    matches!(self.model.types().get(*signature), Type::Callable(_))
                }) =>
            {
                self.synthesize_callable_interface(ty)
            }
            Type::Nominal { symbol, args } => {
                let mut text = self.model.symbols().symbol(symbol).name.clone();
                let mut data = Vec::new();
                let mut effects = Vec::new();
                for arg in args {
                    match self.model.types().get(arg).clone() {
                        Type::EffectRow(row) => {
                            if !row.is_empty() {
                                effects.push(self.render_effect_row_items(&row));
                            }
                        }
                        _ => data.push(self.render_dtsp_type(arg)),
                    }
                }
                if !data.is_empty() || !effects.is_empty() {
                    text.push('<');
                    if !data.is_empty() {
                        text.push_str(&data.join(", "));
                    }
                    if !effects.is_empty() {
                        if !data.is_empty() {
                            text.push(' ');
                        }
                        text.push_str("with ");
                        text.push_str(&effects.join(", "));
                    }
                    text.push('>');
                }
                text
            }
            Type::EffectRow(row) => self.render_effect_row_items(&row),
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let mut text = String::from(if is_readonly { "readonly [" } else { "[" });
                for (index, element) in elements.into_iter().enumerate() {
                    if index > 0 {
                        text.push_str(", ");
                    }
                    if let Some(label) = element.label {
                        text.push_str(&label);
                        text.push_str(": ");
                    }
                    if element.is_rest {
                        text.push_str("...");
                    }
                    text.push_str(&self.render_dtsp_type(element.ty));
                }
                text.push(']');
                text
            }
            Type::Union(members) => {
                let mut parts = Vec::with_capacity(members.len());
                for member in members {
                    let text = self.render_dtsp_type(member);
                    if matches!(self.model.types().get(member), Type::Intersection(_)) {
                        parts.push(format!("({text})"));
                    } else {
                        parts.push(text);
                    }
                }
                parts.join(" | ")
            }
            Type::Intersection(members) => {
                let mut parts = Vec::with_capacity(members.len());
                for member in members {
                    let text = self.render_dtsp_type(member);
                    if matches!(self.model.types().get(member), Type::Union(_)) {
                        parts.push(format!("({text})"));
                    } else {
                        parts.push(text);
                    }
                }
                parts.join(" & ")
            }
            _ => self.model.display_type(ty),
        }
    }

    /// Renders the comma-separated items of an effect row (`E, Policy,
    /// ParseError`).
    fn render_effect_row_items(&mut self, row: &tsp_sema::ty::arena::EffectRow) -> String {
        let mut parts = Vec::new();
        for symbol in &row.row_vars {
            parts.push(self.model.symbols().symbol(*symbol).name.clone());
        }
        for key in &row.injects {
            parts.push(self.render_dtsp_type(key.ty));
        }
        let mut throws = Vec::new();
        self.collect_effect_row_throws(row.throws, &mut throws);
        for ty in throws {
            parts.push(self.render_dtsp_type(ty));
        }
        parts.join(", ")
    }

    fn collect_effect_row_throws(&self, ty: TypeId, out: &mut Vec<TypeId>) {
        if matches!(ty, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
            return;
        }
        match self.model.types().get(ty) {
            Type::Union(members) => {
                for member in members.clone() {
                    self.collect_effect_row_throws(member, out);
                }
            }
            _ => out.push(ty),
        }
    }

    /// Renders a trailing ` with E, ...` clause from a callable's unresolved
    /// effect-row variables.
    pub(super) fn row_var_suffix(&self, vars: &[SymbolId]) -> String {
        if vars.is_empty() {
            return String::new();
        }
        let names = vars
            .iter()
            .map(|symbol| self.model.symbols().symbol(*symbol).name.clone())
            .collect::<Vec<_>>();
        format!(" with {}", names.join(", "))
    }

    /// Renders the ` with E, ...` suffix of the selected overload of a named
    /// callable declaration.
    pub(super) fn row_var_suffix_for_symbol(
        &self,
        symbol: SymbolId,
        overload: Option<usize>,
    ) -> String {
        let Some(ty) = self.model.type_of_symbol(symbol) else {
            return String::new();
        };
        let signature = match self.model.types().get(ty) {
            Type::Callable(_) => Some(ty),
            Type::OverloadSet(signatures) => {
                overload.and_then(|index| signatures.get(index).copied())
            }
            _ => None,
        };
        signature.map_or_else(String::new, |signature| {
            self.row_var_suffix_for_type(signature)
        })
    }

    /// Renders the ` with E, ...` suffix of one lowered callable type.
    fn row_var_suffix_for_type(&self, ty: TypeId) -> String {
        match self.model.types().get(ty) {
            Type::Callable(callable) => self.row_var_suffix(&callable.with_row_vars),
            _ => String::new(),
        }
    }

    /// Renders the ` with E, ...` suffix of a class or interface method
    /// overload. `interface` distinguishes interfaces from classes when both
    /// have the same symbol space lookup shape.
    pub(super) fn row_var_suffix_for_member(
        &self,
        owner: SymbolId,
        is_interface: bool,
        name: &str,
        overload: Option<usize>,
    ) -> String {
        let member = if is_interface {
            self.model
                .registry()
                .interface(owner)
                .and_then(|info| info.members.get(name))
        } else {
            self.model
                .registry()
                .class(owner)
                .and_then(|info| info.members.get(name))
        };
        let Some(signature) = member
            .zip(overload)
            .and_then(|(member, index)| member.overloads.get(index))
        else {
            return String::new();
        };
        self.row_var_suffix_for_type(signature.ty)
    }

    /// Renders the ` with E, ...` suffix of an interface call signature.
    pub(super) fn row_var_suffix_for_call_signature(
        &self,
        owner: SymbolId,
        index: usize,
    ) -> String {
        let Some(signature) = self
            .model
            .registry()
            .call_signatures(owner)
            .and_then(|signatures| signatures.get(index))
        else {
            return String::new();
        };
        self.row_var_suffix(&signature.with_row_vars)
    }

    fn synthesize_callable_interface(&mut self, ty: TypeId) -> String {
        if let Some(name) = self.synthesized_callable_names.get(&ty) {
            return name.clone();
        }
        let signatures: Vec<tsp_sema::ty::arena::CallableType> =
            match self.model.types().get(ty).clone() {
                Type::Callable(callable) => vec![callable],
                Type::OverloadSet(signatures) => signatures
                    .into_iter()
                    .filter_map(
                        |signature| match self.model.types().get(signature).clone() {
                            Type::Callable(callable) => Some(callable),
                            _ => None,
                        },
                    )
                    .collect(),
                _ => return self.model.display_type(ty),
            };
        debug_assert!(!signatures.is_empty());

        let name = loop {
            let candidate = format!("__TspCallable{}", self.next_synthesized_callable);
            self.next_synthesized_callable += 1;
            if self.bound_type_names.insert(candidate.clone()) {
                break candidate;
            }
        };
        // Insert before rendering members so recursive callable signatures can
        // refer to this interface by name.
        self.synthesized_callable_names.insert(ty, name.clone());

        let annotation_sets: Vec<CallableAnnotations> = signatures
            .iter()
            .map(|signature| self.callable_annotation_lines(signature))
            .collect();
        let shared_head = annotation_sets
            .first()
            .filter(|first| annotation_sets.iter().all(|lines| lines.head == first.head))
            .map(|first| first.head.clone())
            .unwrap_or_default();

        let mut text = String::new();
        for line in &shared_head {
            text.push_str(line);
            text.push('\n');
        }
        text.push_str("interface ");
        text.push_str(&name);
        text.push_str(" {\n");
        for (index, signature) in signatures.iter().enumerate() {
            let annotations = &annotation_sets[index];
            let member_head: &[String] = if shared_head == annotations.head {
                &[]
            } else {
                &annotations.head
            };
            for line in member_head.iter().chain(annotations.member.iter()) {
                text.push_str("  ");
                text.push_str(line);
                text.push('\n');
            }
            if signature.is_constructor {
                text.push_str("  new");
            } else {
                text.push_str("  ");
            }
            text.push_str(&self.callable_type_parameters(&signature.type_params));
            let mut params = String::from("(");
            for (param_index, param) in signature.params.iter().enumerate() {
                if param_index > 0 {
                    params.push_str(", ");
                }
                if signature.throws_params.contains(&param_index)
                    || signature.inject_params.contains(&param_index)
                {
                    params.push_str("@Forward ");
                    self.used_forward = true;
                }
                if param.is_rest {
                    params.push_str("...");
                }
                params.push_str(&Self::callable_param_name(signature, param_index));
                if param.is_optional {
                    params.push('?');
                }
                params.push_str(": ");
                params.push_str(&self.render_dtsp_type(param.ty));
            }
            params.push(')');
            text.push_str(&params);
            text.push_str(": ");
            text.push_str(&self.render_dtsp_type(signature.return_type));
            text.push_str(&self.row_var_suffix(&signature.with_row_vars));
            text.push_str(";\n");
        }
        text.push_str("}\n");
        self.synthesized_callable_interfaces.push(text);
        name
    }

    /// Generic callable signatures keep their type parameters on the call
    /// signature itself: `interface Fn { <T>(value: T): T }`. Putting `<T>` on
    /// the interface head would require a type argument at every reference.
    fn callable_type_parameters(&mut self, type_params: &[SymbolId]) -> String {
        if type_params.is_empty() {
            return String::new();
        }
        let mut data = Vec::new();
        let mut effects = Vec::new();
        for symbol in type_params {
            let name = self.model.symbols().symbol(*symbol).name.clone();
            let info = self
                .model
                .registry()
                .type_params(*symbol)
                .and_then(|infos| infos.iter().find(|info| info.symbol == *symbol))
                .cloned();
            if info.as_ref().is_some_and(|info| info.is_effect_row) {
                effects.push(name);
                continue;
            }
            let mut text = name.clone();
            if let Some(info) = info {
                if let Some(constraint) = info.constraint {
                    text.push_str(" extends ");
                    text.push_str(&self.render_dtsp_type(constraint));
                }
                if let Some(default) = info.default {
                    text.push_str(" = ");
                    text.push_str(&self.render_dtsp_type(default));
                }
            }
            data.push(text);
        }
        let mut out = String::from("<");
        if !data.is_empty() {
            out.push_str(&data.join(", "));
            if !effects.is_empty() {
                out.push(' ');
            }
        }
        if !effects.is_empty() {
            out.push_str("with ");
            out.push_str(&effects.join(", "));
        }
        out.push('>');
        out
    }

    fn callable_param_name(signature: &tsp_sema::ty::arena::CallableType, index: usize) -> String {
        signature
            .params
            .get(index)
            .map(|param| param.name.as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("arg{index}"))
    }

    fn callable_annotation_lines(
        &mut self,
        signature: &tsp_sema::ty::arena::CallableType,
    ) -> CallableAnnotations {
        let mut head = Vec::new();
        let member = Vec::new();
        let mut throws = Vec::new();
        match self.model.types().get(signature.throws) {
            Type::Union(members) => {
                for member in members.iter().copied() {
                    if matches!(member, TypeId::NEVER | TypeId::ERROR | TypeId::UNKNOWN) {
                        continue;
                    }
                    let text = self.render_dtsp_type(member);
                    if !throws.contains(&text) {
                        throws.push(text);
                    }
                }
            }
            Type::Never | Type::Error | Type::Unknown => {}
            _ => throws.push(self.render_dtsp_type(signature.throws)),
        }
        if !throws.is_empty() {
            head.push(format!("@Throws({})", throws.join(", ")));
            self.used_throws = true;
        }

        let mut untagged = Vec::new();
        let mut tagged = Vec::new();
        for key in &signature.injects {
            let rendered = self.render_dtsp_type(key.ty);
            if key.operation.is_some() || key.tag.is_none() {
                untagged.push(rendered);
            } else if let Some(tag) = &key.tag {
                tagged.push((rendered, tag.clone()));
            }
        }
        untagged.sort();
        untagged.dedup();
        if !untagged.is_empty() {
            head.push(format!("@Inject({})", untagged.join(", ")));
            self.used_inject = true;
        }
        tagged.sort();
        tagged.dedup();
        for (rendered, tag) in tagged {
            head.push(format!("@Inject({rendered}, {tag:?})"));
            self.used_inject = true;
        }
        CallableAnnotations { head, member }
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
        Type::EffectRow(row) => {
            collect_type_symbols(arena, row.throws, out, seen);
            for key in &row.injects {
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
