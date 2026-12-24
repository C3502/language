//! Validation: statements.

use super::*;

pub(super) fn first_inline_function_type(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Function(_) => Some(type_node.span),
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_inline_function_type(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_inline_function_type(object_type)
            .or_else(|| first_inline_function_type(index_type)),
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            elements.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => first_inline_function_type(type_node),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => first_inline_function_type(check_type)
            .or_else(|| first_inline_function_type(extends_type))
            .or_else(|| first_inline_function_type(true_type))
            .or_else(|| first_inline_function_type(false_type)),
        TypeNodeKind::Comparison { left, right, .. } => {
            first_inline_function_type(left).or_else(|| first_inline_function_type(right))
        }
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::Property(property) => {
                    first_inline_function_type(&property.type_node)
                }
                TypeMemberKind::Method(method)
                | TypeMemberKind::Getter(method)
                | TypeMemberKind::Setter(method) => method
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| {
                        method
                            .return_type
                            .as_ref()
                            .and_then(first_inline_function_type)
                    }),
                TypeMemberKind::CallSignature(signature)
                | TypeMemberKind::ConstructSignature(signature) => signature
                    .parameters
                    .iter()
                    .find_map(|parameter| first_inline_function_type(&parameter.type_node))
                    .or_else(|| first_inline_function_type(&signature.type_node)),
                TypeMemberKind::IndexSignature(signature) => {
                    first_inline_function_type(&signature.parameter_type)
                        .or_else(|| first_inline_function_type(&signature.type_node))
                }
            })
        }
        TypeNodeKind::Mapped(mapped) => first_inline_function_type(&mapped.constraint)
            .or_else(|| {
                mapped
                    .name_type
                    .as_deref()
                    .and_then(first_inline_function_type)
            })
            .or_else(|| first_inline_function_type(&mapped.value_type)),
        TypeNodeKind::TemplateLiteral(template) => {
            template.types.iter().find_map(first_inline_function_type)
        }
        TypeNodeKind::Match(match_expression) => {
            first_inline_function_type(&match_expression.subject).or_else(|| {
                match_expression.arms.iter().find_map(|arm| {
                    first_inline_function_type(&arm.pattern)
                        .or_else(|| arm.guard.as_ref().and_then(first_inline_function_type))
                        .or_else(|| match &arm.body {
                            TypeMatchArmBody::Type(type_node) => {
                                first_inline_function_type(type_node)
                            }
                            TypeMatchArmBody::Block(block) => {
                                block
                                    .statements
                                    .iter()
                                    .find_map(|statement| match statement {
                                        TypeMatchBlockStatement::Yield { type_node, .. }
                                        | TypeMatchBlockStatement::Return { type_node, .. } => {
                                            first_inline_function_type(type_node)
                                        }
                                        TypeMatchBlockStatement::Expression {
                                            type_node, ..
                                        } => first_inline_function_type(type_node),
                                    })
                            }
                        })
                })
            })
        }
        TypeNodeKind::Infer { .. }
        | TypeNodeKind::Wildcard
        | TypeNodeKind::Literal(_)
        | TypeNodeKind::TypeQuery(_) => None,
    }
}

pub(super) fn first_anonymous_callable_signature(type_node: &TypeNode) -> Option<Span> {
    match &type_node.kind {
        TypeNodeKind::Object(object) => {
            object.members.iter().find_map(|member| match &member.kind {
                TypeMemberKind::CallSignature(_) | TypeMemberKind::ConstructSignature(_) => {
                    Some(member.span)
                }
                _ => None,
            })
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments
                .iter()
                .find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => first_anonymous_callable_signature(inner),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => first_anonymous_callable_signature(object_type)
            .or_else(|| first_anonymous_callable_signature(index_type)),
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            elements.iter().find_map(first_anonymous_callable_signature)
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            first_anonymous_callable_signature(type_node)
        }
        _ => None,
    }
}

pub(super) fn pattern_bindings<'a>(pattern: &'a Pattern, bindings: &mut Vec<&'a Identifier>) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => bindings.push(identifier),
        PatternKind::Or(alternatives) => {
            if let Some(alternative) = alternatives.first() {
                pattern_bindings(alternative, bindings);
            }
        }
        PatternKind::Array(array) => {
            for element in &array.elements {
                pattern_bindings(element, bindings);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    pattern_bindings(element, bindings);
                }
            }
        }
        PatternKind::Rest(inner) => pattern_bindings(inner, bindings),
        PatternKind::Type { binding: None, .. }
        | PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_) => {}
    }
}

pub(super) fn mergeable_namespace_declarations(statements: &[Statement]) -> HashSet<String> {
    let mut values = HashSet::new();
    let mut namespaces = HashSet::new();
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        let ExportKind::Declaration(declaration) = &export.kind else {
            continue;
        };
        match &declaration.kind {
            StatementKind::Class(class) if !class.name.name.is_empty() => {
                values.insert(class.name.name.clone());
            }
            StatementKind::Function(function) if !function.name.name.is_empty() => {
                values.insert(function.name.name.clone());
            }
            StatementKind::Enum(enum_declaration) => {
                values.insert(enum_declaration.name.name.clone());
            }
            StatementKind::Interface(interface) => {
                values.insert(interface.name.name.clone());
            }
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.first() {
                    namespaces.insert(segment.name.clone());
                }
            }
            _ => {}
        }
    }
    values.intersection(&namespaces).cloned().collect()
}

pub(super) fn declaration_export_names(statement: &Statement) -> Vec<String> {
    match &statement.kind {
        StatementKind::Function(function) => {
            if function.name.name.is_empty() {
                Vec::new()
            } else {
                vec![function.name.name.clone()]
            }
        }
        StatementKind::Class(class) => {
            if class.name.name.is_empty() {
                Vec::new()
            } else {
                vec![class.name.name.clone()]
            }
        }
        StatementKind::Enum(enum_declaration) => vec![enum_declaration.name.name.clone()],
        StatementKind::Interface(interface) => vec![interface.name.name.clone()],
        StatementKind::TypeAlias(type_alias) => vec![type_alias.name.name.clone()],
        StatementKind::Namespace(namespace) => namespace
            .name
            .segments
            .first()
            .map(|segment| vec![segment.name.clone()])
            .unwrap_or_default(),
        StatementKind::Annotation(annotation) => vec![annotation.name.name.clone()],
        StatementKind::Macro(macro_declaration) => vec![macro_declaration.name.name.clone()],
        StatementKind::Variable(variable) => {
            let mut names = Vec::new();
            for declaration in &variable.declarations {
                collect_binding_names(&declaration.pattern, &mut names);
            }
            names
        }
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StatementScope {
    Module,
    Namespace,
    Local,
}

pub(super) fn validate_statement_placement(
    statements: &[Statement],
    scope: StatementScope,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`import` declarations are only allowed at module or namespace scope",
                ));
            }
            StatementKind::TypeAlias(_) if scope == StatementScope::Local => {
                diagnostics.push(Diagnostic::error(
                    statement.span,
                    "`type` aliases are only allowed at module or namespace scope, or inside a type computation block",
                ));
            }
            StatementKind::Export(export) => {
                if scope == StatementScope::Local {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export` declarations are only allowed at module or namespace scope",
                    ));
                }
                if scope != StatementScope::Module && export_declares_default(export) {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`export default` is only allowed at module top level",
                    ));
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                if scope != StatementScope::Module {
                    diagnostics.push(Diagnostic::error(
                        statement.span,
                        "`declare global` is only allowed at module top level",
                    ));
                }
                for body_statement in &declare_global.body {
                    if !matches!(body_statement.kind, StatementKind::Interface(_)) {
                        diagnostics.push(Diagnostic::error(
                            body_statement.span,
                            "`declare global` may only contain global interface extensions",
                        ));
                    }
                }
            }
            _ => {}
        }

        let mut visitor = PlacementNestedVisitor { diagnostics };
        visit_statement_expressions(statement, &mut visitor);

        if let StatementKind::Namespace(namespace) = &statement.kind {
            validate_statement_placement(&namespace.body, StatementScope::Namespace, diagnostics);
            continue;
        }

        if let StatementKind::Export(export) = &statement.kind {
            if let ExportKind::Declaration(declaration)
            | ExportKind::DefaultDeclaration(declaration) = &export.kind
            {
                validate_statement_placement(
                    std::slice::from_ref(declaration.as_ref()),
                    scope,
                    diagnostics,
                );
            }
            continue;
        }

        for child in validation_child_statements(statement) {
            validate_statement_placement(
                std::slice::from_ref(child),
                StatementScope::Local,
                diagnostics,
            );
        }
    }
}

pub(super) fn export_declares_default(export: &ExportDeclaration) -> bool {
    match &export.kind {
        ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => true,
        ExportKind::Named { specifiers, .. } => specifiers.iter().any(|specifier| {
            specifier
                .exported
                .as_ref()
                .unwrap_or(&specifier.local)
                .as_identifier()
                .is_some_and(|identifier| identifier.name == "default")
                || matches!(
                    specifier.exported.as_ref().unwrap_or(&specifier.local),
                    ModuleExportName::String(string) if string.value == "default"
                )
        }),
        ExportKind::All {
            namespace: Some(namespace),
            ..
        } => match namespace {
            ModuleExportName::Identifier(identifier) => identifier.name == "default",
            ModuleExportName::String(string) => string.value == "default",
        },
        ExportKind::Declaration(_)
        | ExportKind::All {
            namespace: None, ..
        } => false,
    }
}

pub(super) trait NestedValidationVisitor {
    fn expression(&mut self, _expression: &Expression) {}

    fn statements(&mut self, _statements: &[Statement]) {}
}
