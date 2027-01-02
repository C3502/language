//! Import emission, specifier rebasing, and synthesized type imports.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use tsp_sema::stdlib::PRELUDE_NAMES;
use tsp_syntax::ast::{ImportClause, ImportDeclaration, ModuleItem, SourceFile, StmtKind};

use super::Emitter;
use crate::paths::{join_posix, path_to_posix, relative_posix_path};
use crate::render::{quote_string, render_import_specifier};

/// Whether the source module already imports the unaliased `Inject` macro from
/// the standard library. A file that aliases it would need a second import to
/// bind the synthesized annotation name.
pub(super) fn imports_inject(ast: &SourceFile) -> bool {
    imports_unaliased_std_name(ast, "Inject")
}

/// Whether the source module already imports the unaliased `Throws` macro from
/// the standard library. A file that aliases it would need a second import to
/// bind the synthesized annotation name.
pub(super) fn imports_throws(ast: &SourceFile) -> bool {
    imports_unaliased_std_name(ast, "Throws")
}

/// Whether the source module already imports the unaliased `Forward` macro from
/// the standard library.
pub(super) fn imports_forward(ast: &SourceFile) -> bool {
    imports_unaliased_std_name(ast, "Forward")
}

fn imports_unaliased_std_name(ast: &SourceFile, name: &str) -> bool {
    ast.items.iter().any(|item| match item {
        ModuleItem::Import(import) => {
            tsp_syntax::decode_string_literal(&import.source) == "std"
                && import.clause.as_ref().is_some_and(|clause| {
                    clause.named.as_ref().is_some_and(|named| {
                        named.iter().any(|specifier| {
                            specifier.alias.is_none() && specifier.name.name == name
                        })
                    })
                })
        }
        _ => false,
    })
}

impl Emitter<'_> {
    pub(super) fn emit_import(
        &mut self,
        import: &ImportDeclaration,
        indent: &str,
        out: &mut String,
    ) -> Result<(), String> {
        // Side-effect-only imports describe runtime initialization, which is
        // not part of a declaration contract.
        let Some(clause) = &import.clause else {
            return Ok(());
        };
        self.emit_annotations(&import.annotations, indent, out);
        out.push_str(indent);
        out.push_str("import");
        if import.is_type_only {
            out.push_str(" type");
        }
        out.push(' ');
        out.push_str(&self.render_import_clause(clause));
        out.push_str(" from ");
        let specifier = tsp_syntax::decode_string_literal(&import.source);
        out.push_str(&quote_string(&self.rebase_specifier(&specifier)));
        out.push_str(";\n");
        Ok(())
    }

    pub(super) fn render_import_clause(&self, clause: &ImportClause) -> String {
        let mut parts = Vec::new();
        if let Some(default) = &clause.default {
            parts.push(default.name.clone());
        }
        if let Some(namespace) = &clause.namespace {
            parts.push(format!("* as {}", namespace.name));
        }
        if let Some(named) = &clause.named {
            parts.push(format!(
                "{{ {} }}",
                named
                    .iter()
                    .map(render_import_specifier)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        parts.join(", ")
    }

    pub(super) fn rebase_specifier(&self, specifier: &str) -> String {
        if let Some(outputs) = &self.mirror_outputs {
            if let Some(target_id) = self
                .model
                .modules()
                .resolve_specifier(self.module_id, specifier)
            {
                if let Some(target_output) = outputs.get(&target_id) {
                    return relative_posix_path(
                        &path_to_posix(&self.output_dir),
                        &path_to_posix(target_output),
                    )
                    .unwrap_or_else(|_| specifier.to_owned());
                }
            }
        }
        if !(specifier.starts_with("./") || specifier.starts_with("../")) {
            return specifier.to_owned();
        }
        let module_path = self.model.modules().module(self.module_id).path.clone();
        let source_dir = Path::new(&module_path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let joined = join_posix(&path_to_posix(source_dir), specifier);
        relative_posix_path(&path_to_posix(&self.output_dir), &joined).unwrap_or_else(|_| {
            // A lexical fallback is still better than emitting a path relative
            // to the old declaration location. This branch is only reachable
            // when the caller mixes absolute and relative output paths.
            specifier.to_owned()
        })
    }

    /// Emits `import type` lines for non-prelude named types that only appear
    /// in compiler-synthesized text (inferred return types, variable/field
    /// types, and synthesized `@Inject(...)` contracts).
    pub(super) fn emit_inferred_type_imports(&self, out: &mut String) {
        let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut emitted: HashSet<String> = HashSet::new();
        for (name, specifier) in self.inferred_type_import_candidates() {
            if !emitted.insert(name.clone()) {
                continue;
            }
            groups.entry(specifier).or_default().insert(name);
        }
        for (specifier, names) in groups {
            out.push_str("import type { ");
            out.push_str(&names.into_iter().collect::<Vec<_>>().join(", "));
            out.push_str(" } from ");
            out.push_str(&quote_string(&specifier));
            out.push_str(";\n");
        }
    }

    fn inferred_type_import_candidates(&self) -> Vec<(String, String)> {
        let analysis = self.model.analysis();
        let symbols = &analysis.symbols;
        let mut candidates = Vec::new();
        for symbol_id in &self.inferred_type_symbols {
            let symbol = symbols.symbol(*symbol_id);
            if symbol.is_synthetic || symbol.module == self.module_id {
                continue;
            }
            let name = symbol.name.as_str();
            if name.is_empty()
                || PRELUDE_NAMES.contains(&name)
                || self.bound_type_names.contains(name)
            {
                continue;
            }
            let Some(scope) = analysis.module_scopes.get(&symbol.module).copied() else {
                continue;
            };
            let importable = symbols.lookup_type_in_scope(scope, name) == Some(*symbol_id)
                || symbols.lookup_value_in_scope(scope, name) == Some(*symbol_id);
            if !importable {
                continue;
            }
            let module = self.model.modules().module(symbol.module);
            let specifier = if module.is_stdlib {
                module.specifier.clone()
            } else {
                let Some(specifier) = self.relative_specifier_to_module(&module.path) else {
                    continue;
                };
                specifier
            };
            let specifier = self.rebase_specifier(&specifier);
            candidates.push((name.to_owned(), specifier));
        }
        candidates.sort();
        candidates
    }

    fn relative_specifier_to_module(&self, target_path: &str) -> Option<String> {
        let current_path = &self.model.modules().module(self.module_id).path;
        let source_dir = Path::new(current_path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        relative_posix_path(
            &path_to_posix(source_dir),
            &path_to_posix(Path::new(target_path)),
        )
        .ok()
    }
}

/// Collects every name already bound at module scope: existing import bindings
/// and local declarations. Synthesized type imports must not shadow or
/// duplicate these.
pub(super) fn collect_bound_type_names(ast: &SourceFile) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &ast.items {
        match item {
            ModuleItem::Import(import) => {
                let Some(clause) = &import.clause else {
                    continue;
                };
                if let Some(default) = &clause.default {
                    names.insert(default.name.clone());
                }
                if let Some(namespace) = &clause.namespace {
                    names.insert(namespace.name.clone());
                }
                if let Some(named) = &clause.named {
                    for specifier in named {
                        let bound = specifier
                            .alias
                            .as_ref()
                            .unwrap_or(&specifier.name)
                            .name
                            .clone();
                        names.insert(bound);
                    }
                }
            }
            ModuleItem::Statement(statement) => match &statement.kind {
                StmtKind::Decl(declaration) => {
                    // TSP keeps value and type namespaces separate. Value-only
                    // declarations (`function`, `const`) never shadow a type
                    // name, so only type-space declarations suppress the
                    // synthesized `import type`.
                    let type_name = match declaration.as_ref() {
                        tsp_syntax::ast::Declaration::Class(item) => {
                            item.name.as_ref().map(|name| name.name.as_str())
                        }
                        tsp_syntax::ast::Declaration::Interface(item) => {
                            Some(item.name.name.as_str())
                        }
                        tsp_syntax::ast::Declaration::Enum(item) => Some(item.name.name.as_str()),
                        tsp_syntax::ast::Declaration::TypeBlock(item) => {
                            Some(item.name.name.as_str())
                        }
                        tsp_syntax::ast::Declaration::Namespace(item) => {
                            item.name.parts.first().map(|part| part.name.as_str())
                        }
                        _ => None,
                    };
                    if let Some(name) = type_name {
                        names.insert(name.to_owned());
                    }
                }
                StmtKind::TypeAlias(alias) => {
                    names.insert(alias.name.name.clone());
                }
                _ => {}
            },
            ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => {}
        }
    }
    names
}
