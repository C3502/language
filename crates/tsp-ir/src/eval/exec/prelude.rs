//! Shared imports for the Core IR evaluator submodules.
//!
//! Input: none; this module centralizes the runtime, value, and IR names used
//! by every evaluator responsibility.

pub(crate) use std::cell::RefCell;
pub(crate) use std::collections::{HashMap, HashSet};
pub(crate) use std::rc::Rc;

pub(crate) use tsp_diagnostics::{Diagnostic, Label, Severity, SourceId, Span};
pub(crate) use tsp_sema::ModuleId;

pub(crate) use crate::eval::capabilities::EvalCapabilities;
pub(crate) use crate::eval::collection::{MapState, SetState};
pub(crate) use crate::eval::host::MacroHost;
pub(crate) use crate::eval::value::{
    format_float, AstMeta, EvalError, InternalState, RuntimeArray, RuntimeObject, RuntimeValue,
};
pub(crate) use crate::ir::{
    ClassId, CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreFunction, CoreProgram, CoreStmt,
    CoreTarget, CoreUnaryOp, FuncId, GlobalId, LocalId, LoopId, RuntimeTypeDesc,
    ITERATOR_RESULT_ENUM, JSON_VALUE_ENUM,
};
