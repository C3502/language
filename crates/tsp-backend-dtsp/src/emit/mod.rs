//! Declaration AST traversal and `.d.tsp` emission.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use tsp_diagnostics::Span;
use tsp_sema::{ModuleId, SemanticModel, SymbolId};
use tsp_syntax::ast::{ExportKind, ModuleItem, SourceFile};
use tsp_syntax::doc_comment::{normalize_block_indent, DocCommentIndex};

use crate::paths::{path_to_posix, relative_posix_path};

mod decls;
mod imports;
mod members;
mod names;
mod types;

use imports::{collect_bound_type_names, imports_forward, imports_inject, imports_throws};
use names::collect_local_export_names;

pub(super) struct Emitter<'a> {
    pub(super) model: &'a SemanticModel,
    pub(super) module_id: ModuleId,
    pub(super) source: &'a str,
    pub(super) output_dir: PathBuf,
    pub(super) mirror_outputs: Option<HashMap<ModuleId, PathBuf>>,
    pub(super) implementation_path: String,
    pub(super) local_exports: HashSet<String>,
    pub(super) used_implementation: bool,
    pub(super) used_inject: bool,
    pub(super) used_throws: bool,
    pub(super) used_forward: bool,
    pub(super) docs: DocCommentIndex,
    pub(super) module_doc_start: Option<usize>,
    /// Names already bound at module scope (existing imports and local
    /// declarations). Synthesized `import type` lines never shadow them.
    pub(super) bound_type_names: HashSet<String>,
    /// Non-local symbols named by compiler-synthesized type text.
    pub(super) inferred_type_symbols: BTreeSet<SymbolId>,
    /// Private function-signature interfaces synthesized for inferred callable
    /// types, in discovery order.
    pub(super) synthesized_callable_interfaces: Vec<String>,
    /// Interface name already assigned to an inferred callable type.
    pub(super) synthesized_callable_names: HashMap<tsp_sema::ty::TypeId, String>,
    pub(super) next_synthesized_callable: usize,
}

/// Validates one implementation module and emits its declaration text.
pub(super) fn emit_module_declaration(
    model: &SemanticModel,
    module_id: ModuleId,
    output_dtsp_path: &Path,
    mirror_outputs: Option<&HashMap<ModuleId, PathBuf>>,
) -> Result<String, String> {
    let module = model.modules().module(module_id);
    if module.is_declaration_file {
        return Err(format!(
            "cannot generate a declaration file from declaration module `{}`",
            module.path
        ));
    }
    if module.is_stdlib {
        return Err("cannot generate a declaration file from a standard-library module".to_owned());
    }

    let source = model.sources().get(module.source_id).text().to_owned();
    let output_path = output_dtsp_path.to_path_buf();
    let output_dir = output_path
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .to_path_buf();
    let implementation_path = relative_posix_path(
        &path_to_posix(&output_dir),
        &path_to_posix(Path::new(&module.path)),
    )?;
    let local_exports = collect_local_export_names(&module.ast);
    let bound_type_names = collect_bound_type_names(&module.ast);
    let docs = DocCommentIndex::new(&source);
    let emitter = Emitter {
        model,
        module_id,
        source: &source,
        output_dir,
        mirror_outputs: mirror_outputs.cloned(),
        implementation_path,
        local_exports,
        used_implementation: false,
        used_inject: false,
        used_throws: false,
        used_forward: false,
        docs,
        module_doc_start: None,
        bound_type_names,
        inferred_type_symbols: BTreeSet::new(),
        synthesized_callable_interfaces: Vec::new(),
        synthesized_callable_names: HashMap::new(),
        next_synthesized_callable: 0,
    };
    emitter.emit()
}

/// Returns every module specifier used by a static import or re-export.
pub(super) fn relative_module_specifiers(ast: &SourceFile) -> Vec<String> {
    let mut specifiers = Vec::new();
    for item in &ast.items {
        match item {
            ModuleItem::Import(import) => {
                specifiers.push(tsp_syntax::decode_string_literal(&import.source));
            }
            ModuleItem::Export(export) => match &export.kind {
                ExportKind::Named(_, Some(source)) | ExportKind::All(_, source) => {
                    specifiers.push(tsp_syntax::decode_string_literal(source));
                }
                ExportKind::Named(_, None) => {}
            },
            ModuleItem::ExportDefault(_) | ModuleItem::Statement(_) => {}
        }
    }
    specifiers
}

fn module_item_start(item: &ModuleItem) -> Option<u32> {
    Some(match item {
        ModuleItem::Import(import) => import.span.start,
        ModuleItem::Export(export) => export.span.start,
        ModuleItem::ExportDefault(default) => default.span.start,
        ModuleItem::Statement(statement) => statement.span.start,
    })
}

impl Emitter<'_> {
    pub(super) fn emit(mut self) -> Result<String, String> {
        let ast = self.model.modules().module(self.module_id).ast.clone();
        let first_item_start = ast.items.first().and_then(module_item_start);
        let module_doc = self.docs.module_doc(first_item_start).cloned();
        self.module_doc_start = module_doc.as_ref().map(|block| block.start());
        let mut body = String::new();
        for item in &ast.items {
            self.emit_module_item(item, &mut body)?;
        }
        let synthesized = std::mem::take(&mut self.synthesized_callable_interfaces);
        for interface in synthesized {
            body.push_str(&interface);
            body.push('\n');
        }

        let mut imports = String::new();
        if self.used_inject && !imports_inject(&ast) {
            imports.push_str("import { Inject } from \"std\";\n");
        }
        if self.used_throws && !imports_throws(&ast) {
            imports.push_str("import { Throws } from \"std\";\n");
        }
        if self.used_forward && !imports_forward(&ast) {
            imports.push_str("import { Forward } from \"std\";\n");
        }
        if self.used_implementation {
            imports.push_str("import { Implementation } from \"std\";\n");
        }
        self.emit_inferred_type_imports(&mut imports);

        let mut output = String::new();
        if let Some(block) = module_doc {
            output.push_str(&normalize_block_indent(block.raw(), ""));
            output.push('\n');
            if !imports.is_empty() || !body.is_empty() {
                output.push('\n');
            }
        }
        output.push_str(&imports);
        if !imports.is_empty() {
            output.push('\n');
        }
        output.push_str(&body);
        Ok(output)
    }

    /// Emits synthesized `@Inject(...)` annotation lines for an exported
    /// declaration whose source head omitted them. Only called with keys that
    /// are not already declared in the emitted declaration body.
    pub(super) fn emit_synthesized_injects(
        &mut self,
        keys: &[tsp_sema::ty::CapabilityKey],
        indent: &str,
        out: &mut String,
    ) {
        let lines = self.model.inject_annotation_lines(keys);
        if lines.is_empty() {
            return;
        }
        for key in keys {
            self.record_inferred_type(key.ty);
        }
        self.used_inject = true;
        for line in lines {
            out.push_str(indent);
            out.push_str(&line);
            out.push('\n');
        }
    }

    /// Emits a synthesized `@Throws(...)` contract for an exported
    /// declaration whose source head omitted the annotation. `span` matches
    /// the declaration span recorded by the throws-inference pass.
    pub(super) fn emit_synthesized_throws(&mut self, span: Span, indent: &str, out: &mut String) {
        let Some(ty) = self.model.inferred_throws_type(span) else {
            return;
        };
        let lines = self.model.inferred_throws_annotation_lines(span);
        if lines.is_empty() {
            return;
        }
        self.record_inferred_type(ty);
        self.used_throws = true;
        for line in lines {
            out.push_str(indent);
            out.push_str(&line);
            out.push('\n');
        }
    }

    /// Filters forwarded parameter indices to those that still need a
    /// synthesized `@Forward` marker: parameters already authored with
    /// `@Forward` keep their annotation. Records the `Forward` import
    /// requirement when at least one marker is synthesized.
    pub(super) fn needed_forward_indices(
        &mut self,
        params: &[tsp_syntax::ast::Parameter],
        indices: &[usize],
    ) -> Vec<usize> {
        let needed: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|index| {
                params
                    .get(*index)
                    .is_some_and(|param| !self.param_has_forward(param))
            })
            .collect();
        if !needed.is_empty() {
            self.used_forward = true;
        }
        needed
    }

    pub(super) fn slice(&self, span: Span) -> String {
        let start = (span.start as usize).min(self.source.len());
        let end = (span.end as usize).min(self.source.len());
        if start >= end {
            String::new()
        } else {
            self.source[start..end].trim().to_owned()
        }
    }
}
