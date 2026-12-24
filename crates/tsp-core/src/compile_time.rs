use crate::annotations::{declared_value_bindings, ConstantConversion, ConstantValue, Utf16String};
use crate::ast::*;
use crate::ast_helpers::collect_binding_names_set as collect_binding_names;
use crate::evaluation::{iteration_values, ArrayWrites, EvalArray};
use crate::project::{
    normalize_project_path, LinkedExport, LinkedImportEnvironment, LinkedProject, LinkedValue,
};
use crate::span::Span;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod context;
mod errors;
mod evaluator;
mod helpers;
mod indexing;
mod model;

pub(crate) use context::with_program;
pub(crate) use errors::{
    callee_contains_optional_link, chain_receiver, evaluate_call_arguments, into_constant_error,
    strip_parenthesized, ChainValue,
};
pub(crate) use helpers::{iteration_keys, match_tail_expression};
pub(crate) use model::{Context, COMPILE_TIME_DIAGNOSTIC_CODE};
