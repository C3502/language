//! Small, behavior-preserving helpers shared by compiler passes and backends.
//!
//! Keep this module limited to pure AST projections. Semantic decisions stay
//! with the pass that owns them so that sharing a helper never changes a
//! backend's or resolver's rules.

use crate::ast::{
    ArrayBindingElement, BindingPattern, MemberName, ModuleExportName, Pattern, PatternKind,
    StatementKind, TypeMemberName,
};
use std::collections::HashSet;

/// Returns the textual name of an import/export specifier.
pub fn module_export_name(name: &ModuleExportName) -> String {
    module_export_name_ref(name).to_owned()
}

/// Borrowed form of [`module_export_name`] for callers that only need a `&str`.
pub fn module_export_name_ref(name: &ModuleExportName) -> &str {
    match name {
        ModuleExportName::Identifier(identifier) => &identifier.name,
        ModuleExportName::String(string) => &string.value,
    }
}

/// Returns the canonical key for a class/object member name.
///
/// Computed member names have no static key and return `None`.
pub fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

/// Returns the canonical key for a type-member name.
pub fn type_member_name_key(name: &TypeMemberName) -> String {
    match name {
        TypeMemberName::Identifier(identifier) => identifier.name.clone(),
        TypeMemberName::String(string) => string.value.clone(),
        TypeMemberName::Number { text, .. } => text.clone(),
    }
}

fn visit_binding_names(pattern: &BindingPattern, emit: &mut impl FnMut(String)) {
    match pattern {
        BindingPattern::Identifier(identifier) => emit(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        visit_binding_names(pattern, emit);
                    }
                    ArrayBindingElement::Rest(rest) => {
                        visit_binding_names(&rest.pattern, emit);
                    }
                    ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

/// Appends all names bound by a binding pattern to `out`.
pub fn collect_binding_names(pattern: &BindingPattern, out: &mut Vec<String>) {
    visit_binding_names(pattern, &mut |name| out.push(name));
}

/// Inserts all names bound by a binding pattern into a set.
pub fn collect_binding_names_set(pattern: &BindingPattern, out: &mut HashSet<String>) {
    visit_binding_names(pattern, &mut |name| {
        out.insert(name);
    });
}

/// Returns all names bound by a binding pattern in traversal order.
pub fn binding_pattern_names(pattern: &BindingPattern) -> Vec<String> {
    let mut names = Vec::new();
    collect_binding_names(pattern, &mut names);
    names
}

fn visit_pattern_names(pattern: &Pattern, emit: &mut impl FnMut(String)) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => emit(identifier.name.clone()),
        PatternKind::Or(alternatives) => {
            if let Some(alternative) = alternatives.first() {
                visit_pattern_names(alternative, emit);
            }
        }
        PatternKind::Array(array) => {
            for element in &array.elements {
                visit_pattern_names(element, emit);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    visit_pattern_names(element, emit);
                }
            }
        }
        PatternKind::Rest(inner) => visit_pattern_names(inner, emit),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Type { binding: None, .. } => {}
    }
}

/// Appends all names bound by a pattern to `out`.
pub fn collect_pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
    visit_pattern_names(pattern, &mut |name| out.push(name));
}

/// Returns all names bound by a pattern in traversal order.
pub fn pattern_names(pattern: &Pattern) -> Vec<String> {
    let mut names = Vec::new();
    collect_pattern_names(pattern, &mut names);
    names
}

/// Lowercase diagnostic label used by backends for unsupported statements.
pub fn statement_kind_label(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "import",
        StatementKind::Export(_) => "export",
        StatementKind::Function(_) => "function",
        StatementKind::Class(_) => "class",
        StatementKind::Enum(_) => "enum",
        StatementKind::Interface(_) => "interface",
        StatementKind::TypeAlias(_) => "type",
        StatementKind::Namespace(_) => "namespace",
        StatementKind::Annotation(_) => "annotation",
        StatementKind::Macro(_) => "macro",
        StatementKind::DeclareGlobal(_) => "declare global",
        StatementKind::Variable(_) => "let/const",
        StatementKind::Return(_) => "return",
        StatementKind::If(_) => "if",
        StatementKind::While(_) => "while",
        StatementKind::DoWhile(_) => "do-while",
        StatementKind::For(_) => "for",
        StatementKind::ForIn(_) => "for-in",
        StatementKind::ForOf(_) => "for-of",
        StatementKind::Break(_) => "break",
        StatementKind::Continue(_) => "continue",
        StatementKind::Try(_) => "try",
        StatementKind::Using(_) => "using",
        StatementKind::Block(_) => "block",
        StatementKind::Expression(_) => "expression",
        StatementKind::Empty => "empty",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_labels_cover_declaration_forms() {
        assert_eq!(
            statement_kind_label(&StatementKind::Using(crate::ast::UsingStatement {
                span: crate::span::Span::empty(0),
                is_await: false,
                declarations: Vec::new(),
            })),
            "using"
        );
    }
}
