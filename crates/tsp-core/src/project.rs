use crate::annotations::ConstantStrings;
use crate::ast::*;
use crate::ast_helpers::{member_name_key, module_export_name, pattern_names};
use crate::control_flow::CompletionSet as InitializationFlow;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::static_module_path::ModuleExpressionStrings;
use crate::target::{CompilationTarget, FilteredSource};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

mod extension_initialization;

mod exports;
mod linked;
mod model;
mod module_graph;
mod module_resolver;

use exports::*;
use linked::*;
use module_graph::*;
use module_resolver::*;

pub use model::{
    ModuleDependency, ModuleDependencyKind, ModuleDependencyTarget, ModuleExport,
    ModuleExportOrigin, ModuleNamespaceImport, ProjectDiagnostic, ProjectParseFailure,
    ProjectSource,
};

pub(crate) use model::{
    LinkedExport, LinkedExportSemantic, LinkedModule, LinkedNamespace, LinkedProject,
    LinkedSemanticFunctionParameter, LinkedSemanticFunctionSignature, LinkedSemanticLiteral,
    LinkedSemanticType, LinkedSemanticTypeParameter, LinkedType, LinkedValue,
};

pub use linked::{
    ExportKinds, GlobalExtensionConflict, GlobalInterfaceExtension, ProjectModuleGraph,
    ProjectModuleNode,
};

pub(crate) use linked::{
    build_linked_project_from_asts, core_std_origin, linked_origin, standard_declaration_module,
    std_prelude_class_name, type_definition_module, LinkedImport, LinkedImportBinding,
    LinkedImportEnvironment, LinkedNamespaceImport, LinkedQuoteBinding, CORE_STD_DECLARATION_PATH,
};

pub use module_graph::{
    build_module_graph, build_module_graph_with_target, check_modules, check_modules_with_target,
};

pub(crate) use module_graph::build_module_graph_from_rewritten_sources;

pub use module_resolver::normalize_project_path;

pub(crate) use exports::{
    adjacent_exported_namespace_origins, evaluator_type_exports, global_interface_declarations,
    module_candidates, EvaluatorTypeOrigin,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnose(files: &[(&str, &str)]) -> Vec<(String, String)> {
        let sources = files
            .iter()
            .map(|(path, source)| ProjectSource::new(*path, *source))
            .collect::<Vec<_>>();
        check_modules(&sources)
            .into_iter()
            .map(|diagnostic| {
                (
                    diagnostic.path.display().to_string(),
                    diagnostic
                        .diagnostic
                        .code
                        .unwrap_or_else(|| "<none>".to_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn resolves_named_default_star_and_reexports() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import defaultExport, { value, type Shape } from "./lib"
import * as Namespace from "./lib"
import { renamed } from "./bridge"
"#,
            ),
            (
                "src/lib.tsp",
                r#"
export default class Main {}
export const value = 1
export interface Shape {}
export { value as renamed }
"#,
            ),
            ("src/bridge.tsp", r#"export { renamed } from "./lib""#),
        ]);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn reports_missing_and_ambiguous_exports_and_unresolved_modules() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import { missing } from "./a"
import { conflict } from "./a"
import { nowhere } from "./missing"
"#,
            ),
            (
                "src/a.tsp",
                r#"
export * from "./left"
export * from "./right"
"#,
            ),
            ("src/left.tsp", "export const conflict = 1"),
            ("src/right.tsp", "export const conflict = 2"),
        ]);
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "module-export-missing"));
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "ambiguous-export"));
        assert!(diagnostics
            .iter()
            .any(|(_, code)| code == "module-not-found"));
    }

    #[test]
    fn checks_import_kind_against_export_kind() {
        let diagnostics = diagnose(&[
            (
                "src/main.tsp",
                r#"
import { Contract } from "./types"
import type { runtimeValue } from "./values"
"#,
            ),
            ("src/types.tsp", "export interface Contract {}"),
            ("src/values.tsp", "export const runtimeValue = 1"),
        ]);
        assert_eq!(
            diagnostics
                .iter()
                .filter(|(_, code)| code == "module-export-kind")
                .count(),
            2,
            "{diagnostics:?}"
        );
    }

    #[test]
    fn does_not_treat_default_as_visible_through_star_exports() {
        let diagnostics = diagnose(&[
            ("src/main.tsp", "import { default as value } from \"./a\""),
            ("src/a.tsp", "export * from \"./b\""),
            ("src/b.tsp", "export default 1"),
        ]);
        assert_eq!(
            diagnostics
                .iter()
                .filter(|(_, code)| code == "module-export-missing")
                .count(),
            1,
            "{diagnostics:?}"
        );
    }
}
