use crate::ast::{
    ExportKind, ImportDeclaration, ImportSpecifier, ModuleExportName, SourceFile, Statement,
    StatementKind,
};
use crate::diagnostic::Diagnostic;
use crate::project::{build_linked_project_from_asts, normalize_project_path, ProjectSource};
use crate::span::Span;
use crate::target::CompilationTarget;
use std::collections::{BTreeMap, HashMap, HashSet};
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
                crate::parse_syntax_for_path(&source.source, &source.path).ok(),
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
    let ast_files = parsed
        .iter()
        .filter_map(|(path, file)| file.as_ref().map(|file| (path.clone(), file.clone())))
        .collect::<Vec<_>>();
    let linked_project = build_linked_project_from_asts(&ast_files);

    let mut prepared = Vec::new();
    for (index, (path, file)) in parsed.iter().enumerate() {
        let Some(file) = file else { continue };
        let imports = linked_project.import_environment(path, file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(file, Some(&imports));
        let filtered = crate::target::filter_source_file_with_semantics(file, target, &semantics);
        prepared.push((index, path, file, semantics, filtered.source_file));
    }
    pass.diagnostics = crate::macros::project_macro_cycles(
        prepared
            .iter()
            .map(|(_, path, _, _, file)| ((*path).clone(), file.clone()))
            .collect(),
    );
    let cyclic_applications = pass
        .diagnostics
        .iter()
        .map(|(path, d)| (path.clone(), d.span))
        .collect::<HashSet<_>>();

    let mut rewritten_modules = Vec::new();
    for (module_index, path, source_file, semantics, filtered) in prepared {
        let source = &sources[module_index];
        let mut macro_modules = None;
        pass.diagnostics.extend(
            crate::annotations::validate_with_semantics(source_file, &semantics)
                .diagnostics
                .into_iter()
                .filter(|diagnostic| diagnostic.message.contains("cannot modify an import"))
                .map(|diagnostic| (path.clone(), diagnostic)),
        );
        for statement in &filtered.statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            let macro_annotations = import
                .annotations
                .iter()
                .filter(|annotation| {
                    matches!(
                        semantics.resolve_annotation(&annotation.name),
                        crate::annotations::AnnotationSymbol::Macro
                    )
                })
                .collect::<Vec<_>>();
            if macro_annotations.is_empty() {
                continue;
            }
            let macro_modules =
                macro_modules.get_or_insert_with(|| macro_modules_for_project_root(sources, path));
            let mut current = import.clone();
            let mut should_delete = false;
            let mut consumed_annotations = Vec::new();
            for annotation in macro_annotations {
                let annotation_span = annotation.span;
                if cyclic_applications.contains(&(path.clone(), annotation_span)) {
                    // The diagnostic is already attached to this application. Its
                    // target binding is unavailable until the import is rewritten.
                    consumed_annotations.push(annotation_span);
                    break;
                }
                let outcome = execute_import_macro(
                    path,
                    &source.source,
                    source_file,
                    &current,
                    annotation,
                    macro_modules,
                );
                match outcome {
                    ImportMacroOutcome::NotApplicable => {}
                    ImportMacroOutcome::Keep => consumed_annotations.push(annotation_span),
                    ImportMacroOutcome::Delete => {
                        consumed_annotations.push(annotation_span);
                        should_delete = true;
                        break;
                    }
                    ImportMacroOutcome::Rewrite(rewritten) => {
                        consumed_annotations.push(annotation_span);
                        current = rewritten;
                    }
                    ImportMacroOutcome::Diagnostics(diagnostics) => {
                        consumed_annotations.push(annotation_span);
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
            } else {
                current.annotations = import
                    .annotations
                    .iter()
                    .filter(|annotation| !consumed_annotations.contains(&annotation.span))
                    .cloned()
                    .collect();
                if import_bindings_changed(import, &current) {
                    replace_import_ast(&mut pass.source_files[module_index], import.span, &current);
                    edits[module_index].push(SourceEdit {
                        span: import.span,
                        replacement: stable_import_replacement(&current, import.span),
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
                if !consumed_annotations.is_empty() {
                    replace_import_annotations(
                        &mut pass.source_files[module_index],
                        import.span,
                        &current.annotations,
                    );
                    for annotation in &import.annotations {
                        if consumed_annotations.contains(&annotation.span) {
                            edits[module_index].push(SourceEdit {
                                span: annotation.span,
                                replacement: blank_source(&source.source, annotation.span),
                            });
                        }
                    }
                }
            }
        }
        let filtered = match pass.source_files[module_index].as_ref() {
            Some(file) if !edits[module_index].is_empty() => {
                crate::target::filter_source_file_with_semantics(file, target, &semantics)
                    .source_file
            }
            _ => filtered,
        };
        rewritten_modules.push((path.clone(), filtered));
    }
    if edits.iter().any(|changes| !changes.is_empty()) {
        for issue in crate::macros::project_macro_cycles(rewritten_modules) {
            if !pass.diagnostics.contains(&issue) {
                pass.diagnostics.push(issue);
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

pub(crate) fn macro_modules_for_project_root(
    sources: &[ProjectSource],
    root: &Path,
) -> Vec<crate::MacroModule> {
    let files = sources
        .iter()
        .filter_map(|source| {
            crate::parse_syntax_for_path(&source.source, &source.path)
                .ok()
                .map(|source_file| {
                    (
                        normalize_project_path(&source.path),
                        (source.source.clone(), source_file),
                    )
                })
        })
        .collect::<HashMap<_, _>>();
    let macro_closure = macro_module_closure(&files);
    let mut modules = BTreeMap::<(PathBuf, String), crate::MacroModule>::new();
    let mut visited = HashSet::new();
    let mut pending = vec![normalize_project_path(root)];

    while let Some(path) = pending.pop() {
        if !visited.insert(path.clone()) {
            continue;
        }
        let Some((_, source_file)) = files.get(&path) else {
            continue;
        };
        let mut specifiers = Vec::new();
        let mut seen = HashSet::new();
        collect_module_specifiers(&source_file.statements, &mut specifiers, &mut seen);
        for edge in specifiers {
            if !is_relative_specifier(&edge.specifier) {
                continue;
            }
            let Some(target) = unique_relative_module_target(&files, &path, &edge.specifier) else {
                continue;
            };
            if !macro_closure.contains(&path) && !macro_closure.contains(&target) {
                continue;
            }
            let Some((source, _)) = files.get(&target) else {
                continue;
            };
            modules.insert(
                (path.clone(), edge.specifier.clone()),
                crate::MacroModule::with_context(
                    edge.specifier,
                    source.clone(),
                    path.clone(),
                    target.clone(),
                ),
            );
            pending.push(target.clone());
        }
    }

    modules.into_values().collect()
}

#[derive(Debug, Clone)]
struct ModuleSpecifierEdge {
    specifier: String,
    is_reexport: bool,
}

fn collect_module_specifiers(
    statements: &[Statement],
    specifiers: &mut Vec<ModuleSpecifierEdge>,
    seen: &mut HashSet<(String, bool)>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => {
                push_module_specifier(&import.source.value, false, specifiers, seen);
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Named {
                    source: Some(source),
                    ..
                }
                | ExportKind::All { source, .. } => {
                    push_module_specifier(&source.value, true, specifiers, seen);
                }
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_module_specifiers(std::slice::from_ref(declaration), specifiers, seen);
                }
                ExportKind::DefaultExpression(_) | ExportKind::Named { source: None, .. } => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_module_specifiers(&namespace.body, specifiers, seen);
            }
            StatementKind::DeclareGlobal(global) => {
                collect_module_specifiers(&global.body, specifiers, seen);
            }
            _ => {}
        }
    }
}

fn push_module_specifier(
    specifier: &str,
    is_reexport: bool,
    specifiers: &mut Vec<ModuleSpecifierEdge>,
    seen: &mut HashSet<(String, bool)>,
) {
    if seen.insert((specifier.to_owned(), is_reexport)) {
        specifiers.push(ModuleSpecifierEdge {
            specifier: specifier.to_owned(),
            is_reexport,
        });
    }
}

#[derive(Debug, Clone)]
enum LocalImportBinding {
    Named { target: PathBuf },
    Namespace { target: PathBuf },
}

fn local_import_bindings(
    files: &HashMap<PathBuf, (String, SourceFile)>,
    from: &Path,
    source_file: &SourceFile,
) -> HashMap<String, LocalImportBinding> {
    let mut bindings = HashMap::new();
    for statement in &source_file.statements {
        let StatementKind::Import(import) = &statement.kind else {
            continue;
        };
        if import.is_type_only || !is_relative_specifier(&import.source.value) {
            continue;
        }
        let Some(target) = unique_relative_module_target(files, from, &import.source.value) else {
            continue;
        };
        if let Some(default_import) = &import.default_import {
            bindings.insert(
                default_import.name.clone(),
                LocalImportBinding::Named {
                    target: target.clone(),
                },
            );
        }
        if let Some(namespace_import) = &import.namespace_import {
            bindings.insert(
                namespace_import.name.clone(),
                LocalImportBinding::Namespace {
                    target: target.clone(),
                },
            );
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported = module_export_name_value(&specifier.imported);
            let local = specifier
                .local
                .as_ref()
                .map_or_else(|| imported.clone(), |local| local.name.clone());
            bindings.insert(
                local,
                LocalImportBinding::Named {
                    target: target.clone(),
                },
            );
        }
    }
    bindings
}

fn local_reexport_reaches_relevant_module(
    files: &HashMap<PathBuf, (String, SourceFile)>,
    from: &Path,
    source_file: &SourceFile,
    relevant: &HashSet<PathBuf>,
) -> bool {
    let bindings = local_import_bindings(files, from, source_file);
    source_file.statements.iter().any(|statement| {
        let StatementKind::Export(export) = &statement.kind else {
            return false;
        };
        let ExportKind::Named {
            is_type_only: false,
            source: None,
            specifiers,
        } = &export.kind
        else {
            return false;
        };
        specifiers.iter().any(|specifier| {
            if specifier.is_type_only {
                return false;
            }
            let local = module_export_name_value(&specifier.local);
            match bindings.get(&local) {
                Some(LocalImportBinding::Named { target, .. })
                | Some(LocalImportBinding::Namespace { target }) => relevant.contains(target),
                None => false,
            }
        })
    })
}

fn module_export_name_value(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(literal) => literal.value.clone(),
    }
}

fn macro_module_closure(files: &HashMap<PathBuf, (String, SourceFile)>) -> HashSet<PathBuf> {
    let mut relevant = files
        .iter()
        .filter(|(_, (_, source_file))| contains_macro_declaration(&source_file.statements))
        .map(|(path, _)| path.clone())
        .collect::<HashSet<_>>();

    loop {
        let mut changed = false;
        for (path, (_, source_file)) in files {
            if relevant.contains(path) {
                continue;
            }
            let mut specifiers = Vec::new();
            let mut seen = HashSet::new();
            collect_module_specifiers(&source_file.statements, &mut specifiers, &mut seen);
            let reexports_macro = specifiers.iter().any(|edge| {
                edge.is_reexport
                    && is_relative_specifier(&edge.specifier)
                    && unique_relative_module_target(files, path, &edge.specifier)
                        .is_some_and(|target| relevant.contains(&target))
            });
            if reexports_macro
                || local_reexport_reaches_relevant_module(files, path, source_file, &relevant)
            {
                relevant.insert(path.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut closure = relevant;
    let mut pending = closure.iter().cloned().collect::<Vec<_>>();
    while let Some(path) = pending.pop() {
        let Some((_, source_file)) = files.get(&path) else {
            continue;
        };
        let mut specifiers = Vec::new();
        let mut seen = HashSet::new();
        collect_module_specifiers(&source_file.statements, &mut specifiers, &mut seen);
        for edge in specifiers {
            if !is_relative_specifier(&edge.specifier) {
                continue;
            }
            let Some(target) = unique_relative_module_target(files, &path, &edge.specifier) else {
                continue;
            };
            if closure.insert(target.clone()) {
                pending.push(target);
            }
        }
    }
    closure
}

pub(super) fn contains_macro_declaration(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match &statement.kind {
        StatementKind::Macro(_) => true,
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                contains_macro_declaration(std::slice::from_ref(declaration))
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => false,
        },
        StatementKind::Namespace(namespace) => contains_macro_declaration(&namespace.body),
        StatementKind::DeclareGlobal(global) => contains_macro_declaration(&global.body),
        _ => false,
    })
}

fn unique_relative_module_target(
    files: &HashMap<PathBuf, (String, SourceFile)>,
    from: &Path,
    specifier: &str,
) -> Option<PathBuf> {
    let targets = crate::project::module_candidates(from, specifier)
        .into_iter()
        .filter(|candidate| files.contains_key(candidate))
        .collect::<Vec<_>>();
    let [target] = targets.as_slice() else {
        return None;
    };
    Some(target.clone())
}

fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

enum ImportMacroOutcome {
    NotApplicable,
    Keep,
    Delete,
    Rewrite(ImportDeclaration),
    Diagnostics(Vec<Diagnostic>),
}

fn execute_import_macro(
    path: &Path,
    source: &str,
    source_file: &SourceFile,
    import: &ImportDeclaration,
    annotation: &crate::ast::Annotation,
    macro_modules: &[crate::MacroModule],
) -> ImportMacroOutcome {
    let stub = SourceFile {
        span: source_file.span,
        statements: source_file
            .statements
            .iter()
            .filter(|statement| {
                !matches!(
                    &statement.kind,
                    StatementKind::Import(candidate) if candidate.span == import.span
                )
            })
            .cloned()
            .collect(),
        kind: source_file.kind,
        ambient_spans: source_file.ambient_spans.clone(),
        quote_modules: source_file.quote_modules.clone(),
    };

    let world =
        crate::macros::build_import_macro_world(stub, source.to_owned(), Some(path), macro_modules);
    let Some((reference, declaration)) =
        crate::macros::resolve_import_annotation_macro(&world, 0, annotation)
    else {
        return ImportMacroOutcome::NotApplicable;
    };
    let mut state = crate::macros::ExpansionState::new();
    let value = match crate::macros::execute_import_macro_value(
        &world,
        0,
        reference,
        declaration,
        annotation,
        crate::macros::MacroNode::Import(Box::new(import.clone())),
        &mut state,
    ) {
        Ok(value) => value,
        Err(error) => {
            state.push_error(error);
            return ImportMacroOutcome::Diagnostics(state.take_diagnostics());
        }
    };
    let diagnostics = state.take_diagnostics();
    if !diagnostics.is_empty() {
        return ImportMacroOutcome::Diagnostics(diagnostics);
    }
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

fn replace_import_ast(
    source_file: &mut Option<SourceFile>,
    import_span: Span,
    replacement: &ImportDeclaration,
) {
    let Some(source_file) = source_file else {
        return;
    };
    let Some(statement) = source_file
        .statements
        .iter_mut()
        .find(|statement| statement.span == import_span)
    else {
        return;
    };
    let StatementKind::Import(import) = &mut statement.kind else {
        return;
    };
    let span = import.span;
    *import = replacement.clone();
    import.span = span;
}

fn replace_import_annotations(
    source_file: &mut Option<SourceFile>,
    import_span: Span,
    annotations: &[crate::ast::Annotation],
) {
    let Some(source_file) = source_file else {
        return;
    };
    let Some(statement) = source_file
        .statements
        .iter_mut()
        .find(|statement| statement.span == import_span)
    else {
        return;
    };
    let StatementKind::Import(import) = &mut statement.kind else {
        return;
    };
    import.annotations = annotations.to_vec();
}

fn import_bindings_changed(original: &ImportDeclaration, replacement: &ImportDeclaration) -> bool {
    original.is_type_only != replacement.is_type_only
        || !same_optional_identifier(&original.default_import, &replacement.default_import)
        || !same_optional_identifier(&original.namespace_import, &replacement.namespace_import)
        || original.named_imports.len() != replacement.named_imports.len()
        || original
            .named_imports
            .iter()
            .zip(&replacement.named_imports)
            .any(|(original, replacement)| {
                original.is_type_only != replacement.is_type_only
                    || !same_export_name(&original.imported, &replacement.imported)
                    || !same_optional_identifier(&original.local, &replacement.local)
            })
}

fn same_optional_identifier(
    original: &Option<crate::ast::Identifier>,
    replacement: &Option<crate::ast::Identifier>,
) -> bool {
    match (original, replacement) {
        (Some(original), Some(replacement)) => original.name == replacement.name,
        (None, None) => true,
        _ => false,
    }
}

fn same_export_name(original: &ModuleExportName, replacement: &ModuleExportName) -> bool {
    match (original, replacement) {
        (ModuleExportName::Identifier(original), ModuleExportName::Identifier(replacement)) => {
            original.name == replacement.name
        }
        (ModuleExportName::String(original), ModuleExportName::String(replacement)) => {
            original.value == replacement.value
        }
        _ => false,
    }
}

fn stable_import_replacement(import: &ImportDeclaration, span: Span) -> String {
    let mut replacement = render_import(import);
    if replacement.len() < span.len() {
        replacement.push_str(&" ".repeat(span.len() - replacement.len()));
    }
    replacement
}

fn render_import(import: &ImportDeclaration) -> String {
    let mut source = String::from("import");
    if import.is_type_only {
        source.push_str(" type");
    }

    let has_bindings = import.default_import.is_some()
        || import.namespace_import.is_some()
        || !import.named_imports.is_empty();
    if !has_bindings {
        source.push(' ');
        source.push_str(&quoted_string(&import.source.value));
        return source;
    }

    source.push(' ');
    let mut wrote_binding = false;
    if let Some(default_import) = &import.default_import {
        source.push_str(&default_import.name);
        wrote_binding = true;
    }
    if let Some(namespace_import) = &import.namespace_import {
        if wrote_binding {
            source.push_str(", ");
        }
        source.push_str("* as ");
        source.push_str(&namespace_import.name);
        wrote_binding = true;
    }
    if !import.named_imports.is_empty() {
        if wrote_binding {
            source.push_str(", ");
        }
        source.push_str("{ ");
        source.push_str(
            &import
                .named_imports
                .iter()
                .map(render_import_specifier)
                .collect::<Vec<_>>()
                .join(", "),
        );
        source.push_str(" }");
    }
    source.push_str(" from ");
    source.push_str(&quoted_string(&import.source.value));
    source
}

fn render_import_specifier(specifier: &ImportSpecifier) -> String {
    let mut source = String::new();
    if specifier.is_type_only {
        source.push_str("type ");
    }
    source.push_str(&render_export_name(&specifier.imported));
    if let Some(local) = &specifier.local {
        let implicit_local = matches!(
            &specifier.imported,
            ModuleExportName::Identifier(identifier) if identifier.name == local.name
        );
        if !implicit_local {
            source.push_str(" as ");
            source.push_str(&local.name);
        }
    }
    source
}

fn render_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(literal) => quoted_string(&literal.value),
    }
}

fn quoted_string(value: &str) -> String {
    let mut source = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => source.push_str("\\\\"),
            '"' => source.push_str("\\\""),
            '\n' => source.push_str("\\n"),
            '\r' => source.push_str("\\r"),
            '\t' => source.push_str("\\t"),
            '\u{08}' => source.push_str("\\b"),
            '\u{0c}' => source.push_str("\\f"),
            character if character.is_control() => {
                source.push_str(&format!("\\u{{{:x}}}", character as u32));
            }
            character => source.push(character),
        }
    }
    source.push('"');
    source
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

    #[test]
    fn complete_import_rewrite_updates_the_emitted_source() {
        let source = r#"import type { ImportDeclaration } from "std/ast"

macro Redirect(target: ImportDeclaration): ImportDeclaration {
  return quote {
    import Default, { type Named as Local, plain } from "./virtual"
  }
}

@Redirect
import Original, { old as keep } from "./real"
"#;
        let pass = apply_import_macros(&[ProjectSource::new("src/main.tsp", source)], target());
        let rewritten = &pass.sources[0].source;
        assert!(
            rewritten.contains("import Default, { type Named as Local, plain } from \"./virtual\""),
            "{rewritten}"
        );
        assert!(!rewritten.contains("Original"), "{rewritten}");
        assert!(!rewritten.contains("old as keep"), "{rewritten}");
        assert!(!rewritten.contains("./real"), "{rewritten}");

        let parsed = crate::parse_syntax(rewritten).expect("rewritten import source must parse");
        let import = parsed
            .statements
            .iter()
            .find_map(|statement| match &statement.kind {
                StatementKind::Import(import) if import.source.value == "./virtual" => Some(import),
                _ => None,
            })
            .expect("expected the rewritten import in emitted source");
        assert_eq!(
            import
                .default_import
                .as_ref()
                .map(|identifier| identifier.name.as_str()),
            Some("Default")
        );
        assert_eq!(import.named_imports.len(), 2);
        assert!(import.named_imports[0].is_type_only);
    }
}
