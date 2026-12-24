//! Resolver support: 静态类型模型：StaticType、结构属性、函数签名和字面量。

use super::*;

#[derive(Debug, Clone)]
pub(super) enum StaticType {
    Unknown,
    /// A lexical receiver has a nominal upper bound. In an inferred method signature
    /// its own receiver becomes an unbound slot until the method is accessed.
    This(Option<usize>),
    Never,
    Void,
    Object,
    Namespace(String),
    Function {
        signatures: Vec<StaticFunctionSignature>,
    },
    TypeParameter {
        id: usize,
        name: String,
    },
    Tuple(Vec<usize>),
    ReadonlyTuple(Vec<usize>),
    Array(usize),
    ReadonlyArray(usize),
    Promise {
        value: usize,
        error: usize,
    },
    Class(String),
    GenericClass {
        name: String,
        arguments: Vec<usize>,
    },
    Interface(String),
    GenericInterface {
        name: String,
        arguments: Vec<usize>,
    },
    Intersection(Vec<usize>),
    Union(Vec<usize>),
    Boolean,
    Int,
    String,
    Float,
    Symbol,
    Null,
    Undefined,
    Literal(StaticLiteral),
    Enum(String),
    GenericEnum {
        name: String,
        arguments: Vec<usize>,
    },
    EnumMember {
        enum_name: String,
        member: String,
    },
    Structural(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StructuralProperty {
    pub(super) type_id: usize,
    pub(super) readonly: bool,
    pub(super) optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StructuralIndexSignature {
    pub(super) parameter_type: usize,
    pub(super) value_type: usize,
    pub(super) readonly: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct StaticObjectType {
    pub(super) properties: Vec<(String, StructuralProperty)>,
    pub(super) index_signatures: Vec<StructuralIndexSignature>,
}

#[derive(Debug, Clone)]
pub(super) enum DestructuringSource {
    Tuple(Vec<usize>),
    Array(usize),
}

#[derive(Debug, Clone)]
pub(super) struct StaticFunctionSignature {
    pub(super) type_parameters: Vec<StaticTypeParameter>,
    pub(super) parameters: Vec<StaticFunctionParameter>,
    pub(super) return_type: usize,
    pub(super) is_construct: bool,
    pub(super) constructor_owner: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct StaticTypeParameter {
    pub(super) type_id: usize,
    pub(super) constraint: Option<usize>,
    pub(super) default: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParameterDefaults {
    Runtime,
    Annotation,
}

#[derive(Debug, Clone)]
pub(super) struct StaticFunctionParameter {
    pub(super) type_id: usize,
    pub(super) optional: bool,
    pub(super) is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StaticLiteral {
    Int(String),
    String(String),
    Boolean(bool),
    Float(String),
}

impl StaticLiteral {
    pub(super) fn primitive(&self) -> StaticType {
        match self {
            Self::Int(_) => StaticType::Int,
            Self::String(_) => StaticType::String,
            Self::Boolean(_) => StaticType::Boolean,
            Self::Float(_) => StaticType::Float,
        }
    }

    pub(super) fn key(&self) -> String {
        match self {
            Self::Int(value) => format!("int-literal({value})"),
            Self::String(value) => format!("string-literal({value:?})"),
            Self::Boolean(value) => format!("boolean-literal({value})"),
            Self::Float(value) => format!("float-literal({value})"),
        }
    }
}

pub(super) fn std_instance_class_name(static_type: &StaticType) -> Option<&'static str> {
    match static_type {
        StaticType::Object => Some("Object"),
        StaticType::Int | StaticType::Literal(StaticLiteral::Int(_)) => Some("Int"),
        StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => Some("String"),
        StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_)) => Some("Boolean"),
        StaticType::Float | StaticType::Literal(StaticLiteral::Float(_)) => Some("Float"),
        StaticType::Symbol => Some("Symbol"),
        _ => None,
    }
}

pub(super) fn std_prelude_instance_type(canonical: &str) -> Option<StaticType> {
    Some(match std_prelude_class_name(canonical)? {
        "Int" => StaticType::Int,
        "Float" => StaticType::Float,
        "String" => StaticType::String,
        "Boolean" => StaticType::Boolean,
        "Symbol" => StaticType::Symbol,
        "Object" => StaticType::Object,
        _ => return None,
    })
}
