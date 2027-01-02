//! Span predicates and small AST display/binding helpers for the syntax index.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{BindingPattern, Ident, TypeParameter};

/// Returns whether `offset` lies inside `span` (inclusive for empty spans).
pub fn span_contains(span: Span, offset: u32) -> bool {
    if span.is_empty() {
        return offset == span.start;
    }
    span.start <= offset && offset < span.end
}

/// Renders a generic name with its type parameters, e.g. `Box<T, U>`.
pub fn type_parameter_display(name: &str, params: &[TypeParameter]) -> String {
    if params.is_empty() {
        return name.to_string();
    }
    let data: Vec<&str> = params
        .iter()
        .filter(|param| !param.is_effect_row)
        .map(|param| param.name.name.as_str())
        .collect();
    let rows: Vec<&str> = params
        .iter()
        .filter(|param| param.is_effect_row)
        .map(|param| param.name.name.as_str())
        .collect();
    if rows.is_empty() {
        return format!("{name}<{}>", data.join(", "));
    }
    if data.is_empty() {
        return format!("{name}<with {}>", rows.join(", "));
    }
    format!("{name}<{} with {}>", data.join(", "), rows.join(", "))
}

/// Collects every identifier bound by a binding pattern in source order.
pub fn binding_idents(pattern: &BindingPattern) -> Vec<&Ident> {
    fn collect<'a>(pattern: &'a BindingPattern, out: &mut Vec<&'a Ident>) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                if !name.name.is_empty() {
                    out.push(name);
                }
            }
            BindingPattern::Array { elements, rest, .. } => {
                for element in elements.iter().flatten() {
                    collect(element, out);
                }
                if let Some(rest) = rest {
                    collect(rest, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    collect(pattern, &mut out);
    out
}
