//! Standard library: 数据模型.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdExportKind {
    Type,
    Value,
    TypeAndValue,
    BuiltinMacro,
    MetaAnnotation,
}

impl StdExportKind {
    pub const fn has_type(self) -> bool {
        matches!(self, Self::Type | Self::TypeAndValue)
    }

    pub const fn has_value(self) -> bool {
        matches!(
            self,
            Self::Value | Self::TypeAndValue | Self::BuiltinMacro | Self::MetaAnnotation
        )
    }

    pub const fn is_builtin_macro(self) -> bool {
        matches!(self, Self::BuiltinMacro)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdEnumMemberKind {
    Constant,
    Tagged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdEnumMemberValue {
    Number(i64),
    String(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdEnumField {
    pub name: &'static str,
    pub type_name: &'static str,
}

impl StdEnumField {
    pub(super) const fn new(name: &'static str, type_name: &'static str) -> Self {
        Self { name, type_name }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdEnumMember {
    pub name: &'static str,
    pub kind: StdEnumMemberKind,
    pub value: Option<StdEnumMemberValue>,
    pub type_name: Option<&'static str>,
    pub fields: &'static [StdEnumField],
}

impl StdEnumMember {
    pub(super) const fn number(name: &'static str, value: i64) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Constant,
            value: Some(StdEnumMemberValue::Number(value)),
            type_name: None,
            fields: &[],
        }
    }

    pub(super) const fn string(name: &'static str, value: &'static str) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Constant,
            value: Some(StdEnumMemberValue::String(value)),
            type_name: None,
            fields: &[],
        }
    }

    pub(super) const fn tagged(name: &'static str, fields: &'static [StdEnumField]) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Tagged,
            value: None,
            type_name: None,
            fields,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdMemberKind {
    Method,
    Property,
    Constructor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdMemberVisibility {
    Public,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdMember {
    pub name: &'static str,
    pub kind: StdMemberKind,
    pub is_static: bool,
    pub visibility: StdMemberVisibility,
    pub signature: &'static str,
    pub parameters: &'static [&'static str],
    pub return_type: Option<&'static str>,
    pub readonly: bool,
}

impl StdMember {
    pub(super) const fn method(
        name: &'static str,
        signature: &'static str,
        parameters: &'static [&'static str],
        return_type: &'static str,
    ) -> Self {
        Self {
            name,
            kind: StdMemberKind::Method,
            is_static: false,
            visibility: StdMemberVisibility::Public,
            signature,
            parameters,
            return_type: Some(return_type),
            readonly: false,
        }
    }

    pub(super) const fn static_method(
        name: &'static str,
        signature: &'static str,
        parameters: &'static [&'static str],
        return_type: &'static str,
    ) -> Self {
        Self {
            name,
            kind: StdMemberKind::Method,
            is_static: true,
            visibility: StdMemberVisibility::Public,
            signature,
            parameters,
            return_type: Some(return_type),
            readonly: false,
        }
    }

    pub(super) const fn property(
        name: &'static str,
        signature: &'static str,
        return_type: &'static str,
        readonly: bool,
    ) -> Self {
        Self {
            name,
            kind: StdMemberKind::Property,
            is_static: false,
            visibility: StdMemberVisibility::Public,
            signature,
            parameters: &[],
            return_type: Some(return_type),
            readonly,
        }
    }

    pub(super) const fn constructor(
        signature: &'static str,
        parameters: &'static [&'static str],
    ) -> Self {
        Self {
            name: "constructor",
            kind: StdMemberKind::Constructor,
            is_static: false,
            visibility: StdMemberVisibility::Public,
            signature,
            parameters,
            return_type: None,
            readonly: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdTypeContract {
    pub specifier: &'static str,
    pub name: &'static str,
    pub type_parameters: &'static [&'static str],
    pub index_read: Option<&'static str>,
    pub bases: &'static [&'static str],
    pub members: &'static [StdMember],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdExport {
    pub name: &'static str,
    pub kind: StdExportKind,
    pub namespace: bool,
    pub identity: &'static str,
    pub type_arguments: Option<(usize, usize)>,
    pub type_parameter_names: &'static [&'static str],
    pub constructible: bool,
    pub enum_members: Option<&'static [StdEnumMember]>,
}

impl StdExport {
    pub const fn has_type(&self) -> bool {
        self.kind.has_type()
    }

    pub const fn has_value(&self) -> bool {
        self.kind.has_value()
    }

    pub(super) const fn type_only(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::Type,
            namespace: false,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn type_only_with_arity(
        name: &'static str,
        required: usize,
        total: usize,
    ) -> Self {
        Self {
            name,
            kind: StdExportKind::Type,
            namespace: false,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn value(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::Value,
            namespace: false,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn namespace(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::Value,
            namespace: true,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn builtin_macro(name: &'static str, identity: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::BuiltinMacro,
            namespace: false,
            identity,
            type_arguments: None,
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn meta_annotation(name: &'static str, identity: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::MetaAnnotation,
            namespace: false,
            identity,
            type_arguments: None,
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn type_and_value(name: &'static str) -> Self {
        Self::type_and_value_with_arity(name, 0, 0)
    }

    pub(super) const fn type_and_value_with_arity(
        name: &'static str,
        required: usize,
        total: usize,
    ) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            namespace: false,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub(super) const fn class(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            namespace: false,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: true,
            enum_members: None,
        }
    }

    pub(super) const fn generic_class(name: &'static str, required: usize, total: usize) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            namespace: false,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: true,
            enum_members: None,
        }
    }

    pub(super) const fn enumeration(
        name: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
    ) -> Self {
        Self::enumeration_with_parameters(name, required, total, members, &[])
    }

    pub(super) const fn enumeration_with_namespace(
        name: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
    ) -> Self {
        let mut export = Self::enumeration(name, required, total, members);
        export.namespace = true;
        export
    }

    pub(super) const fn enumeration_with_parameters(
        name: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
        type_parameter_names: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            namespace: false,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names,
            constructible: false,
            enum_members: Some(members),
        }
    }
}

pub const PRELUDE_VALUES: &[&str] = &["Int", "Float", "String", "Boolean", "Object", "RegExp"];
pub const PRELUDE_TYPES: &[&str] = PRELUDE_VALUES;
pub const LANGUAGE_TYPES: &[&str] = &["unknown", "never", "void", "null", "undefined"];

pub(super) const OPERATOR_PROTOCOLS: &[&str] = &[
    "Addition",
    "Subtraction",
    "Multiplication",
    "Division",
    "Remainder",
    "Exponentiation",
    "BitwiseAnd",
    "BitwiseOr",
    "BitwiseXor",
    "LeftShift",
    "RightShift",
    "UnsignedRightShift",
    "Positive",
    "Negation",
    "LogicalNot",
    "BitwiseNot",
    "IndexReadable",
    "IndexWritable",
    "Equatable",
    "Comparable",
];

pub(super) const INTERFACE_NAMES: &[&str] = &[
    "Callable",
    "Disposable",
    "Cloneable",
    "Hashable",
    "Iterator",
    "Iterable",
    "Generator",
    "ReadonlyArray",
    "ReadonlyMap",
    "ReadonlySet",
    "ReadonlySetLike",
];

pub fn is_interface_name(name: &str) -> bool {
    OPERATOR_PROTOCOLS.contains(&name) || INTERFACE_NAMES.contains(&name)
}

pub(crate) fn core_export_uses_declaration(name: &str) -> bool {
    PRELUDE_VALUES.contains(&name)
        || matches!(name, "Error" | "AnnotationRetention")
        || (is_interface_name(name) && !OPERATOR_PROTOCOLS.contains(&name))
}

pub(super) const ORDERING_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Less", 0),
    StdEnumMember::number("Equal", 1),
    StdEnumMember::number("Greater", 2),
    StdEnumMember::number("Unordered", 3),
];
