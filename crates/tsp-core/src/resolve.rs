use crate::annotations::AnnotationSemantics;
use crate::ast::*;
use crate::ast_helpers::{
    member_name_key, module_export_name_ref as module_export_name, type_member_name_key,
};
use crate::diagnostic::Diagnostic;
use crate::project::{
    core_std_origin, global_interface_declarations, linked_origin, std_prelude_class_name,
    GlobalInterfaceExtension, LinkedExport, LinkedExportSemantic, LinkedImport,
    LinkedImportEnvironment, LinkedModule, LinkedNamespace, LinkedNamespaceImport,
    LinkedQuoteBinding, LinkedSemanticFunctionParameter, LinkedSemanticFunctionSignature,
    LinkedSemanticLiteral, LinkedSemanticType, LinkedSemanticTypeParameter, LinkedType,
    LinkedValue, CORE_STD_DECLARATION_PATH,
};
use crate::span::Span;
use crate::static_module_path::ModuleExpressionStrings;
use crate::stdlib;
use crate::target::{CompilationTarget, FilteredSource};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod callable_flow;
mod instantiated_heritage;
mod match_payload;
use callable_flow::{CallableFlow, Completion, RejectionSite};
mod binding;
mod contracts;
mod helpers;
mod match_support;
mod member_model;
mod resolver;
mod runtime_descriptors;
mod signatures;
mod state;
mod static_type;
mod std_support;
mod substitution;
mod type_keys;

pub(crate) use runtime_descriptors::{DescriptorAnalysis, DescriptorParameter};
use runtime_descriptors::{DescriptorArgument, DescriptorCallable, DescriptorUse};
pub use runtime_descriptors::{RuntimeDescriptorKind, RuntimeDescriptorRequirement};

pub(crate) use type_keys::{
    alpha_normalized_type_key_for_parameters, alpha_normalized_type_node,
    alpha_normalized_type_parameter_key, entity_name_key, std_type_node, type_key,
};

const STD_PARSE_AST_ORIGIN: &str = "<std:std/ast>::parseAst";

use binding::*;
use contracts::*;
use helpers::*;
pub(crate) use match_support::inferred_type_names;
use match_support::*;
use member_model::*;
use signatures::*;
use state::*;
use static_type::*;
use std_support::*;
use substitution::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub diagnostics: Vec<Diagnostic>,
    pub runtime_descriptor_requirements: Vec<RuntimeDescriptorRequirement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditorTypeSite {
    Binding(Span),
    Return(Span),
    Receiver(Span),
}

pub type EditorTypes = HashMap<EditorTypeSite, String>;

pub fn resolve(source_file: &SourceFile) -> Resolution {
    resolve_with_target(source_file, CompilationTarget::default())
}

pub fn resolve_with_target(source_file: &SourceFile, target: CompilationTarget) -> Resolution {
    let filtered = crate::target::filter_source_file(source_file, target);
    resolve_filtered(&filtered)
}

pub(crate) fn resolve_filtered(filtered: &FilteredSource) -> Resolution {
    resolve_filtered_with_strings(filtered, ModuleExpressionStrings::default(), None)
}

pub(crate) fn resolve_filtered_with_strings(
    filtered: &FilteredSource,
    strings: ModuleExpressionStrings,
    editor_types: Option<&mut EditorTypes>,
) -> Resolution {
    let (mut diagnostics, descriptors) = resolve_filtered_with_imports_and_globals(
        filtered,
        None,
        &[],
        None,
        Some(strings),
        editor_types,
    );
    let (runtime_descriptor_requirements, descriptor_diagnostics) = descriptors.finish();
    diagnostics.extend(
        descriptor_diagnostics
            .into_iter()
            .map(|(_, diagnostic)| diagnostic),
    );
    Resolution {
        diagnostics,
        runtime_descriptor_requirements,
    }
}

pub(crate) fn resolve_filtered_with_imports_and_globals(
    filtered: &FilteredSource,
    linked_imports: Option<LinkedImportEnvironment>,
    global_extensions: &[GlobalInterfaceExtension],
    current_module: Option<&Path>,
    strings: Option<ModuleExpressionStrings>,
    editor_types: Option<&mut EditorTypes>,
) -> (Vec<Diagnostic>, DescriptorAnalysis) {
    let mut resolver = Resolver::new(filtered.unavailable_functions.clone(), filtered.target);
    resolver.editor_types = editor_types.as_ref().map(|_| HashMap::new());
    resolver.module_strings = strings;
    resolver.linked_imports = linked_imports;
    resolver.global_extensions = global_extensions.to_vec();
    resolver.current_module = current_module.map(Path::to_path_buf);
    resolver.diagnostics.extend(filtered.diagnostics.clone());
    resolver.resolve_source_file(&filtered.source_file);
    if let (Some(output), Some(sites)) = (editor_types, resolver.editor_types.take()) {
        for (site, type_id) in sites {
            let is_receiver_or_binding = !matches!(site, EditorTypeSite::Return(_));
            let display_id = if is_receiver_or_binding {
                resolver.widen_literal_type(type_id)
            } else {
                type_id
            };
            output.insert(site, resolver.format_static_type(display_id, true));
        }
    }
    (resolver.diagnostics, resolver.runtime_descriptors)
}

/// Resolve compile-time expressions against the compile-time overload set.
/// Other expressions in this view are checked in their normal target phase.
pub(crate) fn constant_operand_diagnostics(
    file: &SourceFile,
    imports: &LinkedImportEnvironment,
    unavailable: &HashSet<String>,
    target: CompilationTarget,
    extensions: &[GlobalInterfaceExtension],
    import_operands: &[Span],
) -> Vec<Diagnostic> {
    let mut spans = crate::annotations::default_expression_spans(&file.statements);
    spans.extend_from_slice(import_operands);
    if spans.is_empty() {
        return Vec::new();
    }
    let mut resolver = Resolver::new(unavailable.clone(), target);
    resolver.current_module = Some(imports.current.clone());
    resolver.linked_imports = Some(imports.clone());
    resolver.global_extensions = extensions.to_vec();
    resolver.resolve_source_file(file);
    resolver.diagnostics.retain(|diag| {
        spans
            .iter()
            .any(|span| span.start <= diag.span.start && diag.span.end <= span.end)
    });
    resolver.diagnostics
}

pub(crate) fn module_initialization_error_types(
    filtered: &FilteredSource,
    linked_imports: LinkedImportEnvironment,
    global_extensions: &[GlobalInterfaceExtension],
    current_module: &Path,
) -> Vec<TypeNode> {
    let mut resolver = Resolver::new(filtered.unavailable_functions.clone(), filtered.target);
    resolver.linked_imports = Some(linked_imports);
    resolver.global_extensions = global_extensions.to_vec();
    resolver.current_module = Some(current_module.to_path_buf());
    resolver.diagnostics.extend(filtered.diagnostics.clone());
    resolver.resolve_source_file(&filtered.source_file);
    let Some(error) = resolver.module_initialization_error else {
        return Vec::new();
    };
    let module = resolver
        .linked_imports
        .as_ref()
        .and_then(|environment| environment.project.module(current_module));
    resolver.initialization_error_type_nodes(error, module.as_deref())
}

pub fn resolve_source(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = crate::expand(source)?;
    let resolution = resolve(&source_file);
    if resolution.diagnostics.is_empty() {
        Ok(source_file)
    } else {
        Err(resolution.diagnostics)
    }
}
