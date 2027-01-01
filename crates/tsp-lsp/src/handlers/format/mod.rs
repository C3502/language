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

/// Renders the `@Inject(...)` and `@Throws(...)` annotations of a declaration
/// head in canonical form so hover signatures surface capability and failure
/// contracts.
pub fn inject_prefix(annotations: &[Annotation], source: &str) -> String {
    let mut text = String::new();
    for annotation in annotations {
        let name = annotation.name.parts.last().map(|part| part.name.as_str());
        let is_capability = matches!(name, Some("Inject") | Some("Throws"));
        if !is_capability {
            continue;
        }
        text.push('@');
        text.push_str(name.unwrap_or_default());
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
        text.push(' ');
    }
    text
}

/// Formats a generic parameter list such as `<T extends Node = never, U>`.
pub fn type_params_text(params: &[TypeParameter], source: &str) -> String {
    if params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = params
        .iter()
        .map(|param| {
            let mut text = param.name.name.clone();
            if let Some(constraint) = &param.constraint {
                text.push_str(" extends ");
                text.push_str(&type_text(constraint, source));
            }
            if let Some(default) = &param.default {
                text.push_str(" = ");
                text.push_str(&type_text(default, source));
            }
            text
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

/// Formats one parameter, including `...` and `?` markers.
pub fn param_text(param: &Parameter, source: &str) -> String {
    let name = match &param.pattern {
        tsp_syntax::ast::BindingPattern::Ident { name, .. } => name.name.clone(),
        tsp_syntax::ast::BindingPattern::Array { span, .. } => {
            slice_span(source, span.start, span.end)
        }
    };
    let mut text = String::new();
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
    let parts: Vec<String> = params
        .iter()
        .map(|param| param_text(param, source))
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
}

pub(super) fn return_text(display: ReturnDisplay<'_>, source: &str) -> String {
    match display.return_type {
        Some(ty) => format!(": {}", type_text(ty, source)),
        None if display.inferred.is_some() => {
            format!(": {}", display.inferred.unwrap_or("void"))
        }
        None if display.is_async => ": Promise<void>".to_string(),
        None => ": void".to_string(),
    }
}
