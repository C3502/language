//! Or-pattern binding validation for match arms.
//!
//! Inputs are arm patterns; every `A || B` alternative must bind the exact
//! same set of variable names. Mismatches report the missing and unexpected
//! names with diagnostic `E4003`.

use std::collections::BTreeSet;

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::{Pattern, PatternKind};

use super::super::FlowContext;

// ----------------------------------------------------------------------
// Or-pattern binding validation
// ----------------------------------------------------------------------

pub(super) fn validate_or_bindings(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    diagnostics: &mut DiagnosticBag,
) {
    if let PatternKind::Or(alternatives) = &pattern.kind {
        if let Some(first) = alternatives.first() {
            let expected = bound_names(first, 0);
            for alternative in &alternatives[1..] {
                let actual = bound_names(alternative, 0);
                if actual != expected {
                    let missing: Vec<String> = expected.difference(&actual).cloned().collect();
                    let extra: Vec<String> = actual.difference(&expected).cloned().collect();
                    let mut details = Vec::new();
                    if !missing.is_empty() {
                        details.push(format!("missing {}", quote_names(&missing)));
                    }
                    if !extra.is_empty() {
                        details.push(format!("unexpected {}", quote_names(&extra)));
                    }
                    let detail = if details.is_empty() {
                        "different bindings".to_string()
                    } else {
                        details.join("; ")
                    };
                    context.error(
                        diagnostics,
                        "E4003",
                        format!("or-pattern alternatives must bind the same names ({detail})"),
                        pattern.span,
                        "mismatched or-pattern bindings",
                    );
                    break;
                }
                let expected_mutability = bound_mutability(first, 0);
                let actual_mutability = bound_mutability(alternative, 0);
                if expected_mutability
                    .iter()
                    .any(|(name, mutable)| actual_mutability.get(name) != Some(mutable))
                {
                    context.error(
                        diagnostics,
                        "E4005",
                        "or-pattern bindings must have consistent mutability".to_string(),
                        pattern.span,
                        "inconsistent or-pattern binding mutability",
                    );
                    break;
                }
            }
        }
    }
    match &pattern.kind {
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                validate_or_bindings(context, alternative, diagnostics);
            }
        }
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten() {
                validate_or_bindings(context, element, diagnostics);
            }
            if let Some(rest) = rest {
                validate_or_bindings(context, rest, diagnostics);
            }
        }
        PatternKind::Enum {
            args: Some(args), ..
        } => {
            for arg in args {
                validate_or_bindings(context, arg, diagnostics);
            }
        }
        _ => {}
    }
}

fn bound_names(pattern: &Pattern, depth: u32) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if depth > 32 {
        return names;
    }
    match &pattern.kind {
        PatternKind::Ident { name, .. } | PatternKind::Type { name, .. } => {
            if !name.name.is_empty() && name.name != "_" {
                names.insert(name.name.clone());
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                names.extend(bound_names(alternative, depth + 1));
            }
        }
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten() {
                names.extend(bound_names(element, depth + 1));
            }
            if let Some(rest) = rest {
                names.extend(bound_names(rest, depth + 1));
            }
        }
        PatternKind::Enum {
            args: Some(args), ..
        } => {
            for arg in args {
                names.extend(bound_names(arg, depth + 1));
            }
        }
        PatternKind::Wildcard
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Enum { args: None, .. } => {}
    }
    names
}

fn bound_mutability(pattern: &Pattern, depth: u32) -> std::collections::BTreeMap<String, bool> {
    let mut result = std::collections::BTreeMap::new();
    if depth > 32 {
        return result;
    }
    match &pattern.kind {
        PatternKind::Ident { is_mutable, name }
        | PatternKind::Type {
            is_mutable, name, ..
        } => {
            if !name.name.is_empty() && name.name != "_" {
                result.insert(name.name.clone(), *is_mutable);
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                result.extend(bound_mutability(alternative, depth + 1));
            }
        }
        PatternKind::Array { elements, rest } => {
            for element in elements.iter().flatten() {
                result.extend(bound_mutability(element, depth + 1));
            }
            if let Some(rest) = rest {
                result.extend(bound_mutability(rest, depth + 1));
            }
        }
        PatternKind::Enum {
            args: Some(args), ..
        } => {
            for arg in args {
                result.extend(bound_mutability(arg, depth + 1));
            }
        }
        _ => {}
    }
    result
}

fn quote_names(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}
