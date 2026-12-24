//! Annotations: validator facade.

use super::*;

pub(crate) struct AnnotationValidator<'a> {
    pub(crate) metadata: ModuleAnnotations,
    pub(crate) semantics: &'a AnnotationSemantics,
    pub(crate) environment: &'a TypeEnvironment,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) constant_scopes: Vec<ConstantScope<'a>>,
    pub(crate) evaluating_initializers: Vec<&'a Expression>,
    pub(crate) compile_time: Option<crate::compile_time::Context<'a>>,
}

pub(crate) mod annotations_meta;
pub(crate) mod constants_eval;
pub(crate) mod constants_ops;
pub(crate) mod declarations;
pub(crate) mod members;
pub(crate) mod state;
pub(crate) mod statements;
