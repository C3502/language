//! TypeScript-LSP-style signature formatting for hover tooltips.
//!
//! Every function renders one declaration line from the syntax AST using the
//! original source text for type annotations, so generics, defaults, and
//! union types appear exactly as written. Overload counts are appended by the
//! caller through [`overload_suffix`].

mod decl;
mod members;

pub use decl::*;
pub use members::*;

use tsp_syntax::ast::{Annotation, Parameter, TypeNode, TypeParameter};

pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the source text covered by `node`, with whitespace normalized.
pub fn type_text(node: &TypeNode, source: &str) -> String {
    slice_span(source, node.span.start, node.span.end)
}

pub(super) fn slice_span(source: &str, start: u32, end: u32) -> String {
    let start = (start as usize).min(source.len());
    let end = (end as usize).min(source.len());
    if start >= end {
        return String::new();
    }
    collapse_whitespace(&source[start..end])
}

/// Renders one annotation line such as `@Throws(Error)` or `@Inject(Clock)`.
fn annotation_line(annotation: &Annotation, source: &str) -> Option<String> {
    let name = annotation
        .name
        .parts
        .last()
        .map(|part| part.name.as_str())?;
    let mut text = String::from("@");
    text.push_str(name);
    if let Some(arguments) = &annotation.arguments {
        if !arguments.is_empty() {
            let rendered: Vec<String> = arguments
                .iter()
                .map(|argument| {
                    let span = argument.span();
                    slice_span(source, span.start, span.end)
                })
                .collect();
            text.push('(');
            text.push_str(&rendered.join(", "));
            text.push(')');
        }
    }
    Some(text)
}

/// Renders the declaration-head `@Inject(...)` and `@Throws(...)` lines so
/// hover signatures surface capability and failure contracts. Every
/// annotation occupies its own line.
///
/// When `inject_lines` is non-empty it replaces the source `@Inject(...)`
/// annotations with the canonical semantic lines; otherwise source `@Inject`
/// annotations are rendered as written. `throws_lines` behaves the same way
/// for `@Throws(...)`, surfacing contracts inferred from a `.tsp` body when
/// the source omitted the annotation.
pub fn declaration_annotation_prefix(
    annotations: &[Annotation],
    source: &str,
    inject_lines: &[String],
    throws_lines: &[String],
) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut inject_position: Option<usize> = None;
    let mut throws_position: Option<usize> = None;
    for annotation in annotations {
        let name = annotation.name.parts.last().map(|part| part.name.as_str());
        if !matches!(name, Some("Inject") | Some("Throws")) {
            continue;
        }
        let is_inject = name == Some("Inject");
        if is_inject {
            if inject_position.is_none() {
                inject_position = Some(lines.len());
            }
            if !inject_lines.is_empty() {
                continue;
            }
        }
        if name == Some("Throws") {
            if throws_position.is_none() {
                throws_position = Some(lines.len());
            }
            if !throws_lines.is_empty() {
                continue;
            }
        }
        if let Some(line) = annotation_line(annotation, source) {
            lines.push(line);
        }
    }
    if !inject_lines.is_empty() {
        // Derived lines take the place of a source `@Inject(...)`, or sit
        // immediately before the declaration head when the source omitted it.
        let position = inject_position.unwrap_or(lines.len());
        lines.splice(position..position, inject_lines.iter().cloned());
    }
    if !throws_lines.is_empty() {
        let position = throws_position.unwrap_or(lines.len());
        lines.splice(position..position, throws_lines.iter().cloned());
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

/// Formats a generic parameter list such as `<T extends Node = never, U>`.
pub fn type_params_text(params: &[TypeParameter], source: &str) -> String {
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
            text.push_str(&type_text(constraint, source));
        }
        if let Some(default) = &param.default {
            text.push_str(" = ");
            text.push_str(&type_text(default, source));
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

/// Whether a parameter's source annotations spell out `@Forward`.
fn has_forward_annotation(param: &Parameter) -> bool {
    param.annotations.iter().any(|annotation| {
        annotation
            .name
            .parts
            .last()
            .is_some_and(|part| part.name == "Forward")
    })
}

/// Formats one parameter, including `...` and `?` markers.
pub fn param_text(param: &Parameter, source: &str) -> String {
    param_text_with_forward(param, source, false)
}

/// Formats one parameter, prefixing `@Forward` when the parameter forwards
/// its callback's errors/capabilities or authors the annotation explicitly.
pub fn param_text_with_forward(param: &Parameter, source: &str, forward: bool) -> String {
    let name = match &param.pattern {
        tsp_syntax::ast::BindingPattern::Ident { name, .. } => name.name.clone(),
        tsp_syntax::ast::BindingPattern::Array { span, .. } => {
            slice_span(source, span.start, span.end)
        }
    };
    let mut text = String::new();
    if forward || has_forward_annotation(param) {
        text.push_str("@Forward ");
    }
    if param.is_rest {
        text.push_str("...");
    }
    text.push_str(&name);
    if param.is_optional && !param.is_rest {
        text.push('?');
    }
    if let Some(ty) = &param.ty {
        text.push_str(": ");
        text.push_str(&type_text(ty, source));
    }
    text
}

/// Formats a parenthesized parameter list.
pub fn params_text(params: &[Parameter], source: &str) -> String {
    params_text_with_forward(params, source, &[])
}

/// Formats a parameter list, rendering forwarded parameters inline as
/// `@Forward name: Type`.
pub fn params_text_with_forward(params: &[Parameter], source: &str, forward: &[usize]) -> String {
    let parts: Vec<String> = params
        .iter()
        .enumerate()
        .map(|(index, param)| param_text_with_forward(param, source, forward.contains(&index)))
        .collect();
    format!("({})", parts.join(", "))
}

/// Formats the ` (+N overload)` / ` (+N overloads)` suffix.
pub fn overload_suffix(total: usize) -> String {
    if total <= 1 {
        return String::new();
    }
    let extra = total - 1;
    if extra == 1 {
        " (+1 overload)".to_string()
    } else {
        format!(" (+{extra} overloads)")
    }
}

#[derive(Clone, Copy)]
pub struct ReturnDisplay<'a> {
    pub return_type: Option<&'a TypeNode>,
    pub is_async: bool,
    pub inferred: Option<&'a str>,
    pub with_effects: &'a [TypeNode],
}

pub(super) fn return_text(display: ReturnDisplay<'_>, source: &str) -> String {
    let mut text = match display.return_type {
        Some(ty) => format!(": {}", type_text(ty, source)),
        None if display.inferred.is_some() => {
            format!(": {}", display.inferred.unwrap_or("void"))
        }
        None if display.is_async => ": Promise<void>".to_string(),
        None => ": void".to_string(),
    };
    if !display.with_effects.is_empty() {
        let effects: Vec<String> = display
            .with_effects
            .iter()
            .map(|ty| type_text(ty, source))
            .collect();
        text.push_str(" with ");
        text.push_str(&effects.join(", "));
    }
    text
}
