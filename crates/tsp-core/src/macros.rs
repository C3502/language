use crate::annotations::{
    declared_value_bindings, index_utf16_string, push_cooked_utf16_quasi, BuiltinMacro, Utf16String,
};
use crate::ast::*;
use crate::ast_helpers::{collect_binding_names_set as collect_binding_names, module_export_name};
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};
use crate::evaluation::{CastBindings, EvalArray};
use crate::project::EvaluatorTypeOrigin;
use crate::span::Span;
use num_traits::ToPrimitive;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_EXPANSION_DEPTH: usize = 64;
const MAX_EXECUTION_STEPS: usize = 100_000;
const MAX_MACRO_CALL_DEPTH: usize = 64;

mod ast_factory;
mod evaluator;
mod expansion;
mod member_access;
mod model;
mod quote_substitution;
mod quotes;
mod regex;
mod runtime;
mod semantic;
mod source_render;
mod substitute;
mod types;
mod value_types;
mod world;

use ast_factory::*;
use evaluator::*;
use expansion::*;
use member_access::*;
use model::*;
use quote_substitution::*;
use quotes::*;
use runtime::*;
use semantic::*;
use source_render::*;
use substitute::*;
use types::*;
use value_types::*;
use world::*;

pub use model::{MacroExpansion, MacroModule};

pub(crate) use model::{
    ArrayMutation, ExpansionState, MacroDiagnostic, MacroError, MacroNode, MacroReference,
    MacroResult, MacroTypeBinding, MacroTypeBindings, MacroValue, SemanticCanonical,
    SemanticMember, SemanticTypeData, SemanticTypeValue, World,
};

pub(crate) use world::{
    build_import_macro_world, execute_import_macro_value, expand_checked_project_module,
    expand_file_with_source, expand_project_file, expansion_source_files, project_macro_cycles,
    resolve_import_annotation_macro,
};

pub(crate) use types::{standard_macro_type_name, static_type_module_edges};

pub(crate) use expansion::{class_member_kind_name, interface_member_kind_name};

pub(crate) use value_types::node_matches_type_name;

pub(crate) use quotes::{
    callable_value_references, quoted_node_kind, quoted_replacement, visit_quote_references,
};

#[cfg(test)]
#[cfg(test)]
mod semantic_type_tests {
    use super::{node_matches_type_name, MacroNode};

    #[test]
    fn semantic_type_is_not_a_type_node_category() {
        let type_node = crate::parser::parse_type_fragment("String").expect("type syntax");
        let node = MacroNode::Type(Box::new(type_node));

        assert_eq!(node.syntax_kind().as_str(), "TypeReference");
        assert!(node_matches_type_name(&node, "TypeNode"));
        assert!(node_matches_type_name(&node, "TypeReference"));
        assert!(!node_matches_type_name(&node, "Type"));
    }
}
