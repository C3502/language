//! Shared scalar lowering for the standalone and runtime fast-path emitters.
//!
//! Both emitters work on raw C scalars (`int64_t`, `double`, `bool`) instead
//! of `TspValue` handles.  They only differ in the helper prefix they emit
//! (`tsp_sa_` versus `tsp_fast_`) and in how signed integers are recovered
//! from unsigned bit patterns, so the scalar semantics live here once instead
//! of being maintained twice.

mod locals;
mod ops;
mod prelude;

pub(crate) use locals::{
    collect_locals_expr, collect_locals_function, collect_locals_stmt, LocalsMode,
};
pub(crate) use ops::{binary_c, truthy_c, unary_c};
pub(crate) use prelude::SCALAR_PRELUDE;

use super::names::{c_float_literal, c_int_literal, c_string_literal};
use tsp_ir::CoreConst;

/// The scalar categories understood by the native C emitters.
///
/// The standalone subset additionally has class and array references; those
/// are tracked by its own extended kind and converted into a `ScalarKind` for
/// the operations defined here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarKind {
    Int,
    Float,
    Bool,
    String,
    Undefined,
    Void,
}

impl ScalarKind {
    pub(crate) fn is_value(self) -> bool {
        self != Self::Void
    }

    pub(crate) fn c_type(self) -> Option<&'static str> {
        match self {
            Self::Int => Some("int64_t"),
            Self::Float => Some("double"),
            Self::Bool => Some("bool"),
            Self::String => Some("const char *"),
            Self::Undefined => Some("uint8_t"),
            Self::Void => None,
        }
    }

    pub(crate) fn zero(self) -> Option<&'static str> {
        match self {
            Self::Int => Some("INT64_C(0)"),
            Self::Float => Some("0.0"),
            Self::Bool => Some("false"),
            Self::String => Some("NULL"),
            Self::Undefined => Some("UINT8_C(0)"),
            Self::Void => None,
        }
    }
}

/// Which scalar emitter is generating C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarBackend {
    /// Self-contained `tsp_sa_*` helpers emitted into the translation unit.
    Standalone,
    /// `tsp_fast_*` helpers resolved from the runtime header.
    Fast,
}

impl ScalarBackend {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Standalone => "tsp_sa",
            Self::Fast => "tsp_fast",
        }
    }

    pub(crate) fn helper(self, name: &str, arguments: &str) -> String {
        format!("{}_{name}({arguments})", self.prefix())
    }

    /// Whether string values are part of this backend's scalar subset.
    pub(crate) fn supports_strings(self) -> bool {
        matches!(self, Self::Standalone)
    }
}

/// Lowers a scalar constant to its C literal.
///
/// The runtime fast path only accepts `Int`, `Float`, and `Bool` constants;
/// the standalone subset additionally supports `String` and `Undefined`.
pub(crate) fn literal_c(value: &CoreConst, backend: ScalarBackend) -> Option<(ScalarKind, String)> {
    match value {
        CoreConst::Int(value) => Some((ScalarKind::Int, c_int_literal(*value))),
        CoreConst::Float(bits) => Some((ScalarKind::Float, c_float_literal(f64::from_bits(*bits)))),
        CoreConst::Bool(value) => Some((ScalarKind::Bool, value.to_string())),
        CoreConst::String(value) if backend.supports_strings() => {
            Some((ScalarKind::String, c_string_literal(value)))
        }
        CoreConst::Undefined if backend.supports_strings() => {
            Some((ScalarKind::Undefined, "UINT8_C(0)".to_string()))
        }
        _ => None,
    }
}
