//! Value kinds, signatures, and solution tables for the standalone subset.

use std::collections::HashMap;

use tsp_ir::{ClassId, CoreFunction, FuncId, GlobalId};
use tsp_sema::ty::TypeId;

use super::super::scalar::{truthy_c, ScalarBackend, ScalarKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrElem {
    Int,
    Float,
    Bool,
}

/// The native C representation inferred for a standalone value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValueKind {
    Int,
    Float,
    Bool,
    String,
    Undefined,
    Void,
    Class(ClassId),
    Array(ArrElem),
}

impl ValueKind {
    pub(crate) fn is_value(self) -> bool {
        self != Self::Void
    }

    pub(crate) fn field_allowed(self) -> bool {
        matches!(self, Self::Int | Self::Float | Self::Bool | Self::String)
    }

    pub(crate) fn parameter_allowed(self) -> bool {
        self.is_value() && !matches!(self, Self::Array(_) | Self::Undefined)
    }

    pub(crate) fn return_allowed(self) -> bool {
        !matches!(self, Self::Undefined | Self::Array(_))
    }

    pub(crate) fn c_type(self) -> Option<String> {
        Some(match self {
            Self::Int => "int64_t".to_string(),
            Self::Float => "double".to_string(),
            Self::Bool => "bool".to_string(),
            Self::String => "const char *".to_string(),
            Self::Undefined => "uint8_t".to_string(),
            Self::Void => return None,
            Self::Class(class) => format!("TspClass_{} *", class.0),
            Self::Array(elem) => format!("{} *", array_type_name(elem)),
        })
    }

    pub(crate) fn zero(self) -> Option<String> {
        Some(match self {
            Self::Int => "INT64_C(0)".to_string(),
            Self::Float => "0.0".to_string(),
            Self::Bool => "false".to_string(),
            Self::String => "NULL".to_string(),
            Self::Undefined => "UINT8_C(0)".to_string(),
            Self::Void => return None,
            Self::Class(_) | Self::Array(_) => "NULL".to_string(),
        })
    }

    /// Projects the plain scalar categories onto the shared scalar module.
    pub(crate) fn scalar(self) -> Option<ScalarKind> {
        Some(match self {
            Self::Int => ScalarKind::Int,
            Self::Float => ScalarKind::Float,
            Self::Bool => ScalarKind::Bool,
            Self::String => ScalarKind::String,
            Self::Undefined => ScalarKind::Undefined,
            Self::Void => ScalarKind::Void,
            Self::Class(_) | Self::Array(_) => return None,
        })
    }

    pub(crate) fn truthy_c(self, expression: &str) -> Option<String> {
        match self {
            Self::Class(_) | Self::Array(_) => Some(format!("({expression} != NULL)")),
            _ => truthy_c(self.scalar()?, expression, ScalarBackend::Standalone),
        }
    }
}

pub(crate) fn array_type_name(elem: ArrElem) -> &'static str {
    match elem {
        ArrElem::Int => "TspArrI64",
        ArrElem::Float => "TspArrF64",
        ArrElem::Bool => "TspArrBool",
    }
}

pub(crate) fn array_elem_kind(elem: ArrElem) -> ValueKind {
    match elem {
        ArrElem::Int => ValueKind::Int,
        ArrElem::Float => ValueKind::Float,
        ArrElem::Bool => ValueKind::Bool,
    }
}

pub(crate) fn scalar_to_array_elem(kind: ValueKind) -> Option<ArrElem> {
    match kind {
        ValueKind::Int => Some(ArrElem::Int),
        ValueKind::Float => Some(ArrElem::Float),
        ValueKind::Bool => Some(ArrElem::Bool),
        _ => None,
    }
}

pub(crate) fn array_suffix(elem: ArrElem) -> &'static str {
    match elem {
        ArrElem::Int => "i64",
        ArrElem::Float => "f64",
        ArrElem::Bool => "bool",
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub(crate) params: Vec<ValueKind>,
    pub(crate) result: ValueKind,
}

#[derive(Clone, Debug)]
pub(crate) struct FieldInfo {
    pub(crate) name: String,
    pub(crate) kind: ValueKind,
}

#[derive(Clone, Debug)]
pub(crate) struct ClassInfo {
    pub(crate) fields: Vec<FieldInfo>,
    pub(crate) methods: HashMap<String, FuncId>,
}

pub(crate) struct Solution {
    pub(crate) types: HashMap<TypeId, ValueKind>,
    pub(crate) signatures: HashMap<FuncId, Signature>,
    pub(crate) globals: HashMap<GlobalId, ValueKind>,
    pub(crate) classes: HashMap<ClassId, ClassInfo>,
}

pub(crate) struct Owners {
    pub(crate) owner: HashMap<FuncId, ClassId>,
    pub(crate) class_methods: HashMap<(ClassId, String), FuncId>,
}

pub(crate) fn return_key(function: &CoreFunction, owners: &Owners) -> TypeId {
    if owners.owner.contains_key(&function.id) {
        TypeId(0x4000_0000 + function.id.0)
    } else {
        function.return_type
    }
}
