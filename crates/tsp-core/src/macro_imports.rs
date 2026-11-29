use crate::ast::{ImportDeclaration, SourceFile, StatementKind};
use crate::diagnostic::Diagnostic;
use crate::project::{build_linked_project_from_asts, normalize_project_path, ProjectSource};
use crate::target::CompilationTarget;
use std::path::Path;

#[derive(Debug, Clone)]
pub(crate) struct ImportMacroPass {
    pub(crate) sources: Vec<ProjectSource>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

pub(crate) fn apply_import_macros(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> ImportMacroPass {
    let mut pass = ImportMacroPass {
        sources: sources.to_vec(),
        diagnostics: Vec::new(),
    };
    let mut deleted = Vec::new();
    let mut rewrites = Vec::new();
    let mut annotation_diagnostics = Vec::new();
    let parsed = pass
        .sources
        .iter()
        .map(|source| {
            (
                normalize_project_path(&source.path),
                crate::parse_syntax(&source.source).ok(),
            )
        })
        .collect::<Vec<_>>();
    let ast_files = parsed
        .iter()
        .filter_map(|(path, file)| file.as_ref().map(|file| (path.clone(), file.clone())))
        .collect::<Vec<_>>();
    let linked_project = build_linked_project_from_asts(&ast_files);

    for (module_index, source) in pass.sources.iter().enumerate() {
        let path = normalize_project_path(&source.path);
        let Some(source_file) = parsed[module_index].1.clone() else {
            continue;
        };
        let linked_imports = linked_project.import_environment(&path, &source_file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(
            &source_file,
            Some(&linked_imports),
        );
        let filtered =
            crate::target::filter_source_file_with_semantics(&source_file, target, &semantics);
        annotation_diagnostics.extend(
            crate::annotations::validate_with_semantics(&source_file, &semantics)
                .diagnostics
                .into_iter()
                .filter(|diagnostic| diagnostic.message.contains("cannot modify an import"))
                .map(|diagnostic| (path.clone(), diagnostic)),
        );
        for statement in &filtered.source_file.statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            let mut macro_annotations = Vec::new();
            for annotation in &import.annotations {
                match semantics.resolve_annotation(&annotation.name) {
                    crate::annotations::AnnotationSymbol::Macro => {
                        macro_annotations.push(annotation.clone());
                    }
                    crate::annotations::AnnotationSymbol::External => {}
                    _ => {}
                }
            }
            if macro_annotations.is_empty() {
                continue;
            }
            let mut current = import.clone();
            let mut should_delete = false;
            for annotation in macro_annotations {
                let outcome = execute_import_macro(
                    &path,
                    &source.source,
                    module_index,
                    &source_file,
                    &current,
                    &annotation,
                );
                match outcome {
                    ImportMacroOutcome::Keep => {}
                    ImportMacroOutcome::Delete => should_delete = true,
                    ImportMacroOutcome::Rewrite(rewritten) => current = rewritten,
                    ImportMacroOutcome::Diagnostics(diagnostics) => {
                        pass.diagnostics.extend(diagnostics);
                        break;
                    }
                }
            }
            if !should_delete && current.source.value != import.source.value {
                rewrites.push((module_index, import.span, current.source.value));
            }
            if should_delete {
                deleted.push((module_index, current.span));
            }
        }
    }

    for (module_index, source_span) in deleted {
        let original = parsed[module_index]
            .1
            .as_ref()
            .expect("deleted imports came from a parsed source");
        let statements = original
            .statements
            .iter()
            .filter(|statement| statement.span != source_span)
            .cloned()
            .collect();
        pass.sources[module_index].source = render_source_file(&SourceFile {
            span: original.span,
            statements,
        });
    }

    for (module_index, source_span, source) in rewrites {
        let source_file = match crate::parse_syntax(&pass.sources[module_index].source) {
            Ok(source_file) => source_file,
            Err(_) => continue,
        };
        let statements = source_file
            .statements
            .into_iter()
            .map(|mut statement| {
                if statement.span == source_span {
                    if let StatementKind::Import(import) = &mut statement.kind {
                        import.source.value = source.clone();
                    }
                }
                statement
            })
            .collect();
        pass.sources[module_index].source = render_source_file(&SourceFile {
            span: source_file.span,
            statements,
        });
    }

    pass.diagnostics.extend(
        annotation_diagnostics
            .into_iter()
            .map(|(_, diagnostic)| diagnostic),
    );
    pass
}

enum ImportMacroOutcome {
    Keep,
    Delete,
    Rewrite(ImportDeclaration),
    Diagnostics(Vec<Diagnostic>),
}

fn execute_import_macro(
    path: &Path,
    source: &str,
    module_index: usize,
    source_file: &SourceFile,
    import: &ImportDeclaration,
    annotation: &crate::ast::Annotation,
) -> ImportMacroOutcome {
    let mut stub = SourceFile {
        span: source_file.span,
        statements: Vec::new(),
    };
    for statement in &source_file.statements {
        match &statement.kind {
            StatementKind::Import(candidate) if candidate.span == import.span => {}
            StatementKind::Import(_) => stub.statements.push(statement.clone()),
            StatementKind::Macro(_) => stub.statements.push(statement.clone()),
            StatementKind::Export(export) => {
                if let crate::ast::ExportKind::Declaration(declaration) = &export.kind {
                    if matches!(declaration.kind, StatementKind::Macro(_)) {
                        stub.statements.push(statement.clone());
                    }
                }
            }
            _ => {}
        }
    }

    let world = crate::macros::build_import_macro_world(stub, source.to_owned(), Some(path), &[]);
    let Some((reference, declaration)) =
        crate::macros::resolve_import_annotation_macro(&world, 0, annotation)
    else {
        return ImportMacroOutcome::Keep;
    };
    let Some(first) = declaration.parameters.first() else {
        return ImportMacroOutcome::Keep;
    };
    let accepts_import = first
        .type_node
        .as_ref()
        .is_some_and(type_node_accepts_import);
    if !accepts_import {
        return ImportMacroOutcome::Keep;
    }

    let mut state = crate::macros::ExpansionState::new();
    let target =
        crate::macros::MacroValue::Node(crate::macros::MacroNode::Import(Box::new(import.clone())));
    let value = crate::macros::execute_import_macro_value(
        &world,
        module_index,
        reference,
        declaration,
        annotation,
        target,
        &mut state,
    );
    let diagnostics = state.take_diagnostics();
    if !diagnostics.is_empty() {
        return ImportMacroOutcome::Diagnostics(diagnostics);
    }
    let Ok(value) = value else {
        return ImportMacroOutcome::Keep;
    };
    match value {
        crate::macros::MacroValue::Void | crate::macros::MacroValue::Undefined => {
            ImportMacroOutcome::Delete
        }
        crate::macros::MacroValue::String(source) => {
            let mut rewritten = import.clone();
            rewritten.source.value = source;
            ImportMacroOutcome::Rewrite(rewritten)
        }
        crate::macros::MacroValue::Node(crate::macros::MacroNode::Import(rewritten)) => {
            ImportMacroOutcome::Rewrite(*rewritten)
        }
        crate::macros::MacroValue::Node(crate::macros::MacroNode::Statement(statement))
            if matches!(statement.kind, StatementKind::Import(_)) =>
        {
            if let StatementKind::Import(rewritten) = statement.kind {
                ImportMacroOutcome::Rewrite(rewritten)
            } else {
                ImportMacroOutcome::Keep
            }
        }
        crate::macros::MacroValue::Array(values) => {
            for value in values {
                if let crate::macros::MacroValue::String(source) = value {
                    let mut rewritten = import.clone();
                    rewritten.source.value = source;
                    return ImportMacroOutcome::Rewrite(rewritten);
                }
                if let crate::macros::MacroValue::Node(crate::macros::MacroNode::Statement(
                    statement,
                )) = value
                {
                    if let StatementKind::Import(rewritten) = statement.kind {
                        return ImportMacroOutcome::Rewrite(rewritten);
                    }
                }
            }
            ImportMacroOutcome::Keep
        }
        _ => ImportMacroOutcome::Keep,
    }
}

fn type_node_accepts_import(type_node: &crate::ast::TypeNode) -> bool {
    let name = match &type_node.kind {
        crate::ast::TypeNodeKind::Named { name, .. } => name.name.as_str(),
        crate::ast::TypeNodeKind::Qualified { name, .. } => name
            .segments
            .last()
            .map(|segment| segment.name.as_str())
            .unwrap_or_default(),
        _ => return false,
    };
    matches!(
        name,
        "ImportDeclaration" | "Declaration" | "Statement" | "Node"
    )
}

fn render_source_file(source_file: &SourceFile) -> String {
    let mut lines = Vec::new();
    for statement in &source_file.statements {
        if let StatementKind::Import(import) = &statement.kind {
            let mut line = String::from("import ");
            if import.is_type_only {
                line.push_str("type ");
            }
            if let Some(default) = &import.default_import {
                line.push_str(&default.name);
                if import.namespace_import.is_some() || !import.named_imports.is_empty() {
                    line.push_str(", ");
                }
            }
            if let Some(namespace) = &import.namespace_import {
                line.push_str("* as ");
                line.push_str(&namespace.name);
                if !import.named_imports.is_empty() {
                    line.push_str(", ");
                }
            }
            if !import.named_imports.is_empty() {
                line.push('{');
                for (index, specifier) in import.named_imports.iter().enumerate() {
                    if index > 0 {
                        line.push_str(", ");
                    }
                    if specifier.is_type_only {
                        line.push_str("type ");
                    }
                    match &specifier.imported {
                        crate::ast::ModuleExportName::Identifier(identifier) => {
                            line.push_str(&identifier.name);
                        }
                        crate::ast::ModuleExportName::String(string) => {
                            line.push_str(&format!("{:?}", string.value));
                        }
                    }
                    if let Some(local) = &specifier.local {
                        line.push_str(" as ");
                        line.push_str(&local.name);
                    }
                }
                line.push('}');
            } else if import.default_import.is_none() && import.namespace_import.is_none() {
                line.push_str("{}");
            }
            line.push_str(" from ");
            line.push_str(&format!("{:?}", import.source.value));
            lines.push(line);
        }
    }
    lines.join("\n")
}
