use crate::ast::{ImportDeclaration, SourceFile, StatementKind};
use crate::diagnostic::Diagnostic;
use crate::project::{build_linked_project_from_asts, normalize_project_path, ProjectSource};
use crate::span::Span;
use crate::target::CompilationTarget;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct ImportMacroPass {
    pub(crate) sources: Vec<ProjectSource>,
    pub(crate) source_files: Vec<Option<SourceFile>>,
    pub(crate) diagnostics: Vec<(PathBuf, Diagnostic)>,
}

pub(crate) fn apply_import_macros(
    sources: &[ProjectSource],
    target: CompilationTarget,
) -> ImportMacroPass {
    let parsed = sources
        .iter()
        .map(|source| {
            (
                normalize_project_path(&source.path),
                crate::parse_syntax(&source.source).ok(),
            )
        })
        .collect::<Vec<_>>();
    let mut pass = ImportMacroPass {
        sources: sources.to_vec(),
        source_files: parsed
            .iter()
            .map(|(_, source_file)| source_file.clone())
            .collect(),
        diagnostics: Vec::new(),
    };
    let mut edits = vec![Vec::<SourceEdit>::new(); sources.len()];
    let mut reported_load_diagnostics = HashSet::new();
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
        pass.diagnostics.extend(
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
                        pass.diagnostics.extend(
                            diagnostics
                                .into_iter()
                                .map(|diagnostic| (path.clone(), diagnostic)),
                        );
                        break;
                    }
                }
            }
            if should_delete {
                apply_import_ast_edit(&mut pass.source_files[module_index], import.span, None);
                edits[module_index].push(SourceEdit {
                    span: import_deletion_span(import),
                    replacement: blank_source(&source.source, import_deletion_span(import)),
                });
            } else if current.source.value != import.source.value {
                apply_import_ast_edit(
                    &mut pass.source_files[module_index],
                    import.span,
                    Some(&current.source.value),
                );
                edits[module_index].push(SourceEdit {
                    span: import.source.span,
                    replacement: stable_string_replacement(
                        &current.source.value,
                        import.source.span,
                    ),
                });
            }
        }
        let expansion = crate::macros::expand_file_with_source(
            &filtered.source_file,
            &source.source,
            Some(&path),
            &[],
        );
        for diagnostic in expansion.diagnostics {
            if diagnostic.code.as_deref() != Some("macro-import-cycle") {
                continue;
            }
            if reported_load_diagnostics.insert((path.clone(), diagnostic.message.clone())) {
                pass.diagnostics.push((path.clone(), diagnostic));
            }
        }
    }

    for (module_index, module_edits) in edits.into_iter().enumerate() {
        if module_edits.is_empty() {
            continue;
        }
        pass.sources[module_index].source =
            apply_source_edits(&pass.sources[module_index].source, module_edits);
    }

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

#[derive(Clone)]
struct SourceEdit {
    span: Span,
    replacement: String,
}

fn apply_import_ast_edit(
    source_file: &mut Option<SourceFile>,
    import_span: Span,
    replacement: Option<&str>,
) {
    let Some(source_file) = source_file else {
        return;
    };
    if let Some(replacement) = replacement {
        if let Some(statement) = source_file
            .statements
            .iter_mut()
            .find(|statement| statement.span == import_span)
        {
            if let StatementKind::Import(import) = &mut statement.kind {
                import.source.value = replacement.to_owned();
            }
        }
    } else {
        source_file
            .statements
            .retain(|statement| statement.span != import_span);
    }
}

fn import_deletion_span(import: &ImportDeclaration) -> Span {
    let start = import
        .annotations
        .iter()
        .map(|annotation| annotation.span.start)
        .min()
        .unwrap_or(import.span.start);
    Span::new(start, import.span.end)
}

fn stable_string_replacement(value: &str, span: Span) -> String {
    let mut replacement = format!("{value:?}");
    let original_len = span.len();
    if replacement.len() < original_len {
        replacement.push_str(&" ".repeat(original_len - replacement.len()));
    }
    replacement
}

fn blank_source(source: &str, span: Span) -> String {
    let start = span.start.min(source.len());
    let end = span.end.min(source.len());
    let mut bytes = source.as_bytes()[start..end].to_vec();
    for byte in &mut bytes {
        if !matches!(*byte, b'\n' | b'\r') {
            *byte = b' ';
        }
    }
    String::from_utf8(bytes).expect("replacing source bytes with ASCII preserves UTF-8")
}

fn apply_source_edits(source: &str, mut edits: Vec<SourceEdit>) -> String {
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.span.start));
    let mut source = source.to_owned();
    for edit in edits {
        let start = edit.span.start.min(source.len());
        let end = edit.span.end.min(source.len());
        if start > end || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
            continue;
        }
        source.replace_range(start..end, &edit.replacement);
    }
    source
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::StatementKind;
    use crate::project::ProjectSource;
    use crate::target::{Architecture, CompilationTarget, EvaluationPhase, Platform};

    fn target() -> CompilationTarget {
        CompilationTarget {
            platform: Platform::Linux,
            architecture: Architecture::X64,
            evaluation: EvaluationPhase::Runtime,
        }
    }

    fn statement_spans(source: &str) -> Vec<(usize, usize)> {
        crate::parse_syntax(source)
            .expect("source should parse")
            .statements
            .iter()
            .filter(|statement| {
                matches!(
                    statement.kind,
                    StatementKind::Variable(_) | StatementKind::Function(_)
                )
            })
            .map(|statement| (statement.span.start, statement.span.end))
            .collect()
    }

    #[test]
    fn import_macro_rewrite_preserves_surrounding_source_comments_and_spans() {
        let source = r#"// header
import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote { import "./bbbb" }
}

const before = 1
// keep me
@Redirect
import "./aaaa"
const after = 2
// footer
"#;
        let pass = apply_import_macros(&[ProjectSource::new("src/main.tsp", source)], target());
        let rewritten = &pass.sources[0].source;
        assert!(rewritten.contains("// header"), "{rewritten}");
        assert!(rewritten.contains("const before = 1"), "{rewritten}");
        assert!(rewritten.contains("// keep me"), "{rewritten}");
        assert!(rewritten.contains("const after = 2"), "{rewritten}");
        assert!(rewritten.contains("// footer"), "{rewritten}");
        assert!(rewritten.contains("\"./bbbb\""), "{rewritten}");
        assert!(!rewritten.contains("\"./aaaa\""), "{rewritten}");
        assert_eq!(statement_spans(source), statement_spans(rewritten));
    }

    #[test]
    fn deleted_import_preserves_surrounding_source_and_line_structure() {
        let source = r#"// header
import type { ImportDeclaration } from "std/ast"

macro Skip(target: ImportDeclaration): void {}

const before = 1
@Skip
import "./missing"
const after = 2
"#;
        let pass = apply_import_macros(&[ProjectSource::new("src/main.tsp", source)], target());
        let rewritten = &pass.sources[0].source;
        assert!(rewritten.contains("// header"), "{rewritten}");
        assert!(rewritten.contains("const before = 1"), "{rewritten}");
        assert!(rewritten.contains("const after = 2"), "{rewritten}");
        assert!(!rewritten.contains("./missing"), "{rewritten}");
        assert_eq!(source.len(), rewritten.len());
        assert_eq!(source.lines().count(), rewritten.lines().count());
        assert_eq!(statement_spans(source), statement_spans(rewritten));
    }
}
