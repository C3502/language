use std::collections::{HashMap, HashSet};

use tsp::ast::*;
use tsp::stdlib_sources::sources;
use tsp::{parse_for_path, Span};

#[derive(Debug)]
struct Missing {
    specifier: &'static str,
    line: usize,
    column: usize,
    snippet: String,
}

fn declaration_path(specifier: &str) -> String {
    if specifier == "std" {
        "std/index.d.tsp".to_owned()
    } else {
        format!("{specifier}.d.tsp")
    }
}

fn line_column(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = before
        .rsplit_once('\n')
        .map_or(before.len() + 1, |(_, tail)| tail.len() + 1);
    (line, column)
}

fn has_jsdoc_before(source: &str, start: usize) -> bool {
    let prefix = source[..start.min(source.len())].trim_end();
    prefix.ends_with("*/")
        && prefix
            .rfind("/*")
            .is_some_and(|open| prefix[open..].starts_with("/**"))
}

fn source_snippet(source: &str, span: Span) -> String {
    source
        .get(span.start..span.end)
        .and_then(|text| text.lines().next())
        .unwrap_or("")
        .trim()
        .chars()
        .take(96)
        .collect()
}

fn doc_start(span: Span, annotations: &[Annotation]) -> usize {
    annotations
        .first()
        .map_or(span.start, |annotation| annotation.span.start)
}

fn statement_annotations(statement: &Statement) -> &[Annotation] {
    match &statement.kind {
        StatementKind::Function(declaration) => &declaration.annotations,
        StatementKind::Class(declaration) => &declaration.annotations,
        StatementKind::Enum(declaration) => &declaration.annotations,
        StatementKind::Interface(declaration) => &declaration.annotations,
        StatementKind::TypeAlias(declaration) => &declaration.annotations,
        StatementKind::Namespace(declaration) => &declaration.annotations,
        StatementKind::Annotation(declaration) => &declaration.annotations,
        StatementKind::Macro(declaration) => &declaration.annotations,
        StatementKind::Import(declaration) => &declaration.annotations,
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                statement_annotations(inner)
            }
            _ => &[],
        },
        _ => &[],
    }
}

fn check_node(
    specifier: &'static str,
    source: &str,
    span: Span,
    annotations: &[Annotation],
    checked: &mut usize,
    missing: &mut Vec<Missing>,
) {
    *checked += 1;
    let start = doc_start(span, annotations);
    if has_jsdoc_before(source, start) {
        return;
    }
    let (line, column) = line_column(source, start);
    missing.push(Missing {
        specifier,
        line,
        column,
        snippet: source_snippet(source, span),
    });
}

fn check_declaration(
    specifier: &'static str,
    source: &str,
    statement: &Statement,
    checked: &mut usize,
    missing: &mut Vec<Missing>,
) {
    match &statement.kind {
        StatementKind::Class(declaration) => {
            for member in &declaration.members {
                let access = match &member.kind {
                    ClassMemberKind::Field(field) => field.modifiers.access,
                    ClassMemberKind::Method(method) => method.modifiers.access,
                    ClassMemberKind::Getter(getter) => getter.modifiers.access,
                    ClassMemberKind::Setter(setter) => setter.modifiers.access,
                    ClassMemberKind::Constructor(constructor) => constructor.modifiers.access,
                    ClassMemberKind::IndexSignature(_) => None,
                    ClassMemberKind::StaticBlock(_) => continue,
                };
                if access == Some(AccessModifier::Private) {
                    continue;
                }
                check_node(
                    specifier,
                    source,
                    member.span,
                    &member.annotations,
                    checked,
                    missing,
                );
            }
        }
        StatementKind::Interface(declaration) => {
            for member in &declaration.members {
                if matches!(
                    member.kind,
                    InterfaceMemberKind::Return(_) | InterfaceMemberKind::TypeAlias(_)
                ) {
                    continue;
                }
                check_node(
                    specifier,
                    source,
                    member.span,
                    &member.annotations,
                    checked,
                    missing,
                );
            }
        }
        StatementKind::Enum(declaration) => {
            for member in &declaration.members {
                check_node(specifier, source, member.span, &[], checked, missing);
            }
        }
        StatementKind::Annotation(declaration) => {
            if let Some(constructor) = &declaration.constructor {
                check_node(specifier, source, constructor.span, &[], checked, missing);
            }
        }
        _ => {}
    }
}

fn remember<'a>(
    locals: &mut HashMap<&'a str, &'a Statement>,
    identifier: &'a Identifier,
    statement: &'a Statement,
) {
    locals.entry(identifier.name.as_str()).or_insert(statement);
}

fn local_declarations(statements: &[Statement]) -> HashMap<&str, &Statement> {
    let mut locals = HashMap::new();
    for statement in statements {
        match &statement.kind {
            StatementKind::Function(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Class(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Enum(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Interface(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::TypeAlias(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Annotation(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Macro(declaration) => {
                remember(&mut locals, &declaration.name, statement);
            }
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(identifier) = declaration.pattern.as_identifier() {
                        remember(&mut locals, identifier, statement);
                    }
                }
            }
            _ => {}
        }
    }
    locals
}

#[test]
fn public_stdlib_declarations_have_jsdoc() {
    let mut checked = 0;
    let mut missing = Vec::new();

    for (specifier, source) in sources() {
        let path = declaration_path(specifier);
        let ast = parse_for_path(source, path)
            .unwrap_or_else(|diagnostics| panic!("{specifier}: {diagnostics:#?}"));
        let locals = local_declarations(&ast.statements);
        let mut checked_targets = HashSet::new();

        for statement in &ast.statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    check_node(
                        specifier,
                        source,
                        statement.span,
                        statement_annotations(statement),
                        &mut checked,
                        &mut missing,
                    );
                    check_declaration(specifier, source, inner, &mut checked, &mut missing);
                }
                ExportKind::Named {
                    specifiers,
                    source: None,
                    ..
                } => {
                    for specifier_name in specifiers {
                        let Some(identifier) = specifier_name.local.as_identifier() else {
                            continue;
                        };
                        let Some(target) = locals.get(identifier.name.as_str()) else {
                            continue;
                        };
                        if !checked_targets.insert(target.span.start) {
                            continue;
                        }
                        check_node(
                            specifier,
                            source,
                            target.span,
                            statement_annotations(target),
                            &mut checked,
                            &mut missing,
                        );
                        check_declaration(specifier, source, target, &mut checked, &mut missing);
                    }
                }
                _ => {}
            }
        }
    }

    assert!(
        checked > 0,
        "the JSDoc coverage walker did not find any public declarations"
    );
    assert!(
        missing.is_empty(),
        "{} public standard-library declarations lack a leading JSDoc block (checked {checked}):\n{}",
        missing.len(),
        missing
            .iter()
            .map(|entry| format!(
                "  {}:{}:{} `{}`",
                entry.specifier, entry.line, entry.column, entry.snippet
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
