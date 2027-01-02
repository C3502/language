//! Type, signature, annotation, and expression rendering helpers.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    AccessModifier, Annotation, AnnotationDeclaration, BindingPattern, ConstantEnumMember,
    EnumConstantValue, ExportModifier, ImportSpecifier, Parameter, TaggedEnumMember, TypeBlockItem,
    TypeNode, TypeParameter,
};
use tsp_syntax::doc_comment::{normalize_block_indent, DocBlock};

use crate::emit::Emitter;

impl Emitter<'_> {
    pub(super) fn field_type(
        &mut self,
        _name_span: Span,
        ty: Option<&TypeNode>,
        _span: Span,
    ) -> String {
        if let Some(ty) = ty {
            return self.slice(ty.span);
        }
        // Field declarations use the field name span to identify their symbol.
        // `field_type` is called with that span by the field renderer.
        if let Some(symbol) = self.model.analysis().span_refs.get(&_name_span).copied() {
            if let Some(ty) = self.model.type_of_symbol(symbol) {
                return self.render_inferred_type(ty);
            }
        }
        "unknown".to_owned()
    }

    pub(super) fn render_type_params(&self, params: &[TypeParameter]) -> String {
        if params.is_empty() {
            return String::new();
        }
        let mut data = Vec::new();
        let mut effects = Vec::new();
        for param in params {
            if param.is_effect_row {
                effects.push(param.name.name.clone());
                continue;
            }
            let mut text = param.name.name.clone();
            if let Some(constraint) = &param.constraint {
                text.push_str(" extends ");
                text.push_str(&self.slice(constraint.span));
            }
            if let Some(default) = &param.default {
                text.push_str(" = ");
                text.push_str(&self.slice(default.span));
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

    pub(super) fn render_params(&self, params: &[Parameter]) -> String {
        self.render_params_with_forward(params, &[])
    }

    /// Renders a parameter list, synthesizing `@Forward` before each parameter
    /// index whose callback effects are forwarded. Parameters that already
    /// spell out `@Forward` keep their authored annotation.
    pub(super) fn render_params_with_forward(
        &self,
        params: &[Parameter],
        forward: &[usize],
    ) -> String {
        format!(
            "({})",
            params
                .iter()
                .enumerate()
                .map(|(index, param)| {
                    self.render_parameter_with_forward(param, forward.contains(&index))
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    pub(super) fn render_parameter(&self, param: &Parameter) -> String {
        self.render_parameter_with_forward(param, false)
    }

    fn render_parameter_with_forward(&self, param: &Parameter, forward: bool) -> String {
        let mut text = String::new();
        if forward && !self.param_has_forward(param) {
            text.push_str("@Forward ");
        }
        for annotation in &param.annotations {
            text.push_str(&self.render_annotation(annotation));
            text.push(' ');
        }
        if let Some(access) = param.access {
            text.push_str(access_prefix(access));
        }
        if param.is_readonly {
            text.push_str("readonly ");
        }
        if param.is_rest {
            text.push_str("...");
        }
        text.push_str(&self.render_binding_pattern(&param.pattern));
        if param.is_optional && !param.is_rest {
            text.push('?');
        }
        if let Some(ty) = &param.ty {
            text.push_str(": ");
            text.push_str(&self.slice(ty.span));
        }
        text
    }

    pub(super) fn param_has_forward(&self, param: &Parameter) -> bool {
        param
            .annotations
            .iter()
            .any(|annotation| self.model.is_std_macro_annotation(annotation, "Forward"))
    }

    pub(super) fn render_binding_pattern(&self, pattern: &BindingPattern) -> String {
        match pattern {
            BindingPattern::Ident { name, .. } => name.name.clone(),
            BindingPattern::Array { span, .. } => self.slice(*span),
        }
    }

    pub(super) fn render_return_type(
        &self,
        explicit: Option<&TypeNode>,
        inferred: Option<&str>,
        default_void: bool,
    ) -> String {
        if let Some(ty) = explicit {
            return format!(": {}", self.slice(ty.span));
        }
        if let Some(inferred) = inferred {
            return format!(": {inferred}");
        }
        if default_void {
            ": void".to_owned()
        } else {
            String::new()
        }
    }

    pub(super) fn emit_doc_comment(&self, decl_start: u32, indent: &str, out: &mut String) {
        let Some(block) = self.docs.doc_before(decl_start) else {
            return;
        };
        if self.module_doc_start == Some(block.start()) {
            return;
        }
        out.push_str(&self.render_doc_block(block, indent));
        out.push('\n');
    }

    pub(super) fn render_doc_block(&self, block: &DocBlock, indent: &str) -> String {
        normalize_block_indent(block.raw(), indent)
    }

    pub(super) fn emit_annotations(
        &self,
        annotations: &[Annotation],
        indent: &str,
        out: &mut String,
    ) {
        for annotation in annotations {
            if is_implementation_annotation(annotation) {
                continue;
            }
            out.push_str(indent);
            out.push_str(&self.render_annotation(annotation));
            out.push('\n');
        }
    }

    pub(super) fn render_annotation(&self, annotation: &Annotation) -> String {
        let mut text = format!(
            "@{}",
            annotation
                .name
                .parts
                .iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>()
                .join(".")
        );
        if let Some(arguments) = &annotation.arguments {
            text.push('(');
            let rendered = arguments
                .iter()
                .map(|argument| self.slice(argument.span()).trim().to_string())
                .collect::<Vec<_>>();
            text.push_str(&rendered.join(", "));
            text.push(')');
        }
        text
    }

    pub(super) fn emit_implementation_annotation(
        &mut self,
        symbol: Option<&str>,
        indent: &str,
        out: &mut String,
    ) {
        self.used_implementation = true;
        out.push_str(indent);
        out.push_str("@Implementation(");
        out.push_str(&quote_string(&self.implementation_path));
        if let Some(symbol) = symbol {
            out.push_str(", ");
            out.push_str(&quote_string(symbol));
        }
        out.push_str(")\n");
    }
}

pub(super) fn export_prefix(export: ExportModifier) -> &'static str {
    match export {
        ExportModifier::None => "",
        ExportModifier::Export => "export ",
        ExportModifier::ExportDefault => "export default ",
    }
}

pub(super) fn emit_member_prefix(
    out: &mut String,
    access: Option<AccessModifier>,
    is_static: bool,
    is_abstract: bool,
    is_readonly: bool,
) {
    if let Some(access) = access {
        out.push_str(access_prefix(access));
    }
    if is_static {
        out.push_str("static ");
    }
    if is_abstract {
        out.push_str("abstract ");
    }
    if is_readonly {
        out.push_str("readonly ");
    }
}

pub(super) fn access_prefix(access: AccessModifier) -> &'static str {
    match access {
        AccessModifier::Public => "public ",
        AccessModifier::Protected => "protected ",
        AccessModifier::Private => "private ",
    }
}

pub(super) fn child_indent(indent: &str) -> String {
    format!("{indent}  ")
}

pub(super) fn annotation_constructor_start(
    source: &str,
    annotation: &AnnotationDeclaration,
) -> Option<u32> {
    let mut position = skip_trivia(source, annotation.name.span.end as usize)?;
    if !source[position..].starts_with('{') {
        return None;
    }
    position = skip_trivia(source, position + 1)?;
    if source[position..].starts_with("constructor")
        && source[position + "constructor".len()..]
            .chars()
            .next()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
    {
        Some(position as u32)
    } else {
        None
    }
}

pub(super) fn skip_trivia(source: &str, mut position: usize) -> Option<usize> {
    loop {
        let rest = source.get(position..)?;
        let trimmed = rest.trim_start();
        position += rest.len() - trimmed.len();
        if source[position..].starts_with("//") {
            let newline = source[position..].find('\n')?;
            position += newline + 1;
            continue;
        }
        if source[position..].starts_with("/*") {
            let close = source[position + 2..].find("*/")?;
            position += 2 + close + 2;
            continue;
        }
        return Some(position);
    }
}

pub(super) fn render_import_specifier(specifier: &ImportSpecifier) -> String {
    let mut text = String::new();
    if specifier.is_type_only {
        text.push_str("type ");
    }
    text.push_str(&specifier.name.name);
    if let Some(alias) = &specifier.alias {
        text.push_str(" as ");
        text.push_str(&alias.name);
    }
    text
}

pub(super) fn render_constant_enum_member(member: &ConstantEnumMember) -> String {
    let mut text = member.name.name.clone();
    if let Some(value) = &member.value {
        text.push_str(" = ");
        match value {
            EnumConstantValue::Int { negative, raw } => {
                if *negative {
                    text.push('-');
                }
                text.push_str(raw);
            }
            EnumConstantValue::String(raw) => text.push_str(raw),
        }
    }
    text
}

pub(super) fn render_tagged_enum_member(
    member: &TaggedEnumMember,
    emitter: &Emitter<'_>,
) -> String {
    format!(
        "{}({})",
        member.name.name,
        member
            .params
            .iter()
            .map(|param| emitter.render_parameter(param))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub(super) fn type_block_item_span(item: &TypeBlockItem) -> Span {
    match item {
        TypeBlockItem::TypeAlias(alias) => alias.span,
        TypeBlockItem::Return(statement) => statement.span,
        TypeBlockItem::Match(match_expression) => match_expression.span,
    }
}

pub(super) fn is_implementation_annotation(annotation: &Annotation) -> bool {
    annotation
        .name
        .parts
        .last()
        .is_some_and(|part| part.name == "Implementation")
}

pub(super) fn quote_string(value: &str) -> String {
    let mut text = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => text.push_str("\\\\"),
            '"' => text.push_str("\\\""),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            other => text.push(other),
        }
    }
    text.push('"');
    text
}
