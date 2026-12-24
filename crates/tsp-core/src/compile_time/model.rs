//! Compile-time evaluation: 编译期求值状态、预算和上下文模型。

use super::*;

use crate::annotations::ConstantValue;
use crate::evaluation::{ArrayWrites, EvalArray};
use crate::project::{LinkedImportEnvironment, LinkedProject};
use crate::span::Span;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub(crate) const COMPILE_TIME_DIAGNOSTIC_CODE: &str = "compile-time-evaluation";

pub(super) const INSTRUCTION_BUDGET: usize = 100_000;
pub(super) const RECURSION_BUDGET: usize = 64;
pub(super) const VALUE_BUDGET: usize = 10_000;
pub(super) const RESULT_SIZE_BUDGET: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FunctionKey {
    Local {
        path: PathBuf,
        name: String,
    },
    Namespace {
        path: PathBuf,
        local: String,
    },
    Module {
        path: PathBuf,
        local: String,
        exported: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CalleeKind {
    Runtime,
    CompileTime,
}

#[derive(Debug, Clone)]
pub(super) enum Completion {
    Normal,
    Return(ConstantValue),
    MatchYield { value: ConstantValue, span: Span },
    Break,
    Continue,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Frame {
    pub(super) type_parameters: HashSet<String>,
    pub(super) values: HashMap<String, ConstantValue>,
    pub(super) bindings: HashSet<String>,
}

#[derive(Debug, Clone)]
pub(super) struct Budget {
    pub(super) instructions: usize,
    pub(super) values: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleState<'a> {
    pub(super) cast_types: crate::evaluation::CastBindings,
    pub(super) path: PathBuf,
    pub(super) source_file: &'a SourceFile,
    pub(super) imports: LinkedImportEnvironment,
    pub(super) semantics: crate::annotations::AnnotationSemantics,
    pub(super) value_bindings: HashSet<String>,
    pub(super) unavailable_functions: HashSet<String>,
    pub(super) functions: HashMap<String, FunctionDeclaration>,
    pub(super) constants: HashMap<String, &'a Expression>,
    pub(super) annotation_constants: std::cell::RefCell<HashMap<String, ConstantValue>>,
    pub(super) constant_arrays:
        std::cell::RefCell<HashMap<(String, Span), EvalArray<ConstantValue>>>,
    pub(super) enums: HashMap<String, &'a EnumDeclaration>,
}

impl ModuleState<'_> {
    // Annotation operands and top-level calls can run in separate evaluators.
    // Each successful read of the same module binding must expose the same array.
    pub(super) fn share_constant_array(&self, name: &str, span: Span, value: &mut ConstantValue) {
        if let ConstantValue::Array(array) = value {
            let mut arrays = self.constant_arrays.borrow_mut();
            *array = arrays
                .entry((name.to_owned(), span))
                .or_insert_with(|| {
                    array.freeze(ConstantValue::as_array);
                    array.clone()
                })
                .clone();
        }
    }

    pub(super) fn declares_value(&self, name: &str) -> bool {
        self.value_bindings.contains(name) || self.unavailable_functions.contains(name)
    }
}

#[derive(Debug)]
pub(crate) struct Context<'a> {
    pub(super) array_writes: std::rc::Rc<std::cell::RefCell<ArrayWrites<ConstantValue>>>,
    pub(super) modules: std::rc::Rc<HashMap<PathBuf, ModuleState<'a>>>,
    pub(super) linked: LinkedProject,
    pub(super) current_path: PathBuf,
}

impl Clone for Context<'_> {
    fn clone(&self) -> Self {
        Self {
            array_writes: self.array_writes.clone(),
            modules: self.modules.clone(),
            linked: self.linked.clone(),
            current_path: self.current_path.clone(),
        }
    }
}
