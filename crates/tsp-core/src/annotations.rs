mod constant_strings;
mod constraints;
pub(crate) mod metadata;
pub(crate) mod nominal;
use crate::project::LinkedType;
pub(crate) use constant_strings::ConstantStrings;
use metadata::{AnnotationSite, EffectiveAnnotation, ModuleAnnotations};
use nominal::DeclarationScope;

use crate::ast::*;
use crate::ast_helpers::{collect_binding_names_set, module_export_name};
use crate::compile_time::{
    callee_contains_optional_link, chain_receiver, evaluate_call_arguments, ChainValue,
};
use crate::diagnostic::Diagnostic;
use crate::evaluation::EvalArray;
use crate::project::{
    LinkedExport, LinkedImportEnvironment, LinkedNamespace, LinkedProject, LinkedQuoteBinding,
    LinkedValue,
};
use crate::span::Span;
use crate::stdlib;
use std::collections::{HashMap, HashSet};

mod constants;
mod environment;
mod model;
mod semantics;
mod validator;

use constants::*;
use environment::*;
use model::*;
use semantics::*;
use validator::*;

pub(crate) use model::{
    AnnotationNamespace, AnnotationParameterRule, AnnotationSymbol, BuiltinMacro, LinkedAnnotation,
    MetaAnnotation, StdEnum, UserAnnotationRule,
};
pub use model::{AnnotationRetention, AnnotationTarget};

pub(crate) use semantics::AnnotationSemantics;

pub(crate) use constants::{
    apply_constant_binary, apply_constant_conversion, apply_constant_unary,
    collect_local_annotation_names, conditional_macro_argument_diagnostics, constant_index_value,
    constant_is_truthy, constant_matches_pattern_literal, constant_to_string,
    default_expression_spans, evaluate_constant_index, evaluate_constant_length,
    evaluate_module_initializer, index_utf16_string, link_time_scalar_constants,
    parse_float_literal, parse_int_literal, parse_number_literal, push_cooked_utf16_quasi,
    validate, validate_with_semantics, validate_with_semantics_and_compile_time,
    AnnotationValidation, ConstantConversion, ConstantEvaluationError, ConstantValue, Utf16String,
};

pub(crate) use environment::{annotation_rule_from_declaration, declared_value_bindings};
