use crate::annotations::{
    conditional_macro_argument_diagnostics, AnnotationSemantics, BuiltinMacro, StdEnum,
};
use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::str::FromStr;

mod annotations;
mod conditions;
mod expressions;
mod filter;
mod host;
mod model;
mod nested;
mod selection;
mod statements;

pub(crate) use annotations::conditional_is_active;
pub(crate) use filter::filter_source_file_with_semantics;
pub use filter::{filter_source_file, FilteredSource};
pub use model::{Architecture, CompilationTarget, EvaluationPhase, Platform};

use conditions::*;
use host::*;
use selection::*;
use statements::*;
