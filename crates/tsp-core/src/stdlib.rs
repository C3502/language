//! Canonical module layout for the v0.1.62 standard library.
//!
//! The frontend uses these tables for import validation and for assigning
//! type-argument arity to imported standard-library symbols. Runtime
//! implementations live outside the compiler.

mod ast;

pub(super) use ast::{exports as ast_exports, AST_NODE_TYPE_NAMES};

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
    Transparent,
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
    const fn new(name: &'static str, type_name: &'static str) -> Self {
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
    const fn number(name: &'static str, value: i64) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Constant,
            value: Some(StdEnumMemberValue::Number(value)),
            type_name: None,
            fields: &[],
        }
    }

    const fn string(name: &'static str, value: &'static str) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Constant,
            value: Some(StdEnumMemberValue::String(value)),
            type_name: None,
            fields: &[],
        }
    }

    const fn transparent(name: &'static str, type_name: &'static str) -> Self {
        Self {
            name,
            kind: StdEnumMemberKind::Transparent,
            value: None,
            type_name: Some(type_name),
            fields: &[],
        }
    }

    const fn tagged(name: &'static str, fields: &'static [StdEnumField]) -> Self {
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
    const fn method(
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

    const fn static_method(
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

    const fn property(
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

    const fn constructor(signature: &'static str, parameters: &'static [&'static str]) -> Self {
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

    const fn type_only(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::Type,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    const fn type_only_with_arity(name: &'static str, required: usize, total: usize) -> Self {
        Self {
            name,
            kind: StdExportKind::Type,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    const fn value(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::Value,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    pub const fn builtin_macro(name: &'static str, identity: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::BuiltinMacro,
            identity,
            type_arguments: None,
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    const fn meta_annotation(name: &'static str, identity: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::MetaAnnotation,
            identity,
            type_arguments: None,
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    const fn type_and_value(name: &'static str) -> Self {
        Self::type_and_value_with_arity(name, 0, 0)
    }

    const fn type_and_value_with_arity(name: &'static str, required: usize, total: usize) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: None,
        }
    }

    const fn class(name: &'static str) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            identity: name,
            type_arguments: Some((0, 0)),
            type_parameter_names: &[],
            constructible: true,
            enum_members: None,
        }
    }

    const fn generic_class(name: &'static str, required: usize, total: usize) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: true,
            enum_members: None,
        }
    }

    const fn enumeration(
        name: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
    ) -> Self {
        Self::enumeration_with_parameters(name, required, total, members, &[])
    }

    const fn enumeration_with_parameters(
        name: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
        type_parameter_names: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            identity: name,
            type_arguments: Some((required, total)),
            type_parameter_names,
            constructible: false,
            enum_members: Some(members),
        }
    }

    const fn enumeration_alias(
        name: &'static str,
        identity: &'static str,
        required: usize,
        total: usize,
        members: &'static [StdEnumMember],
    ) -> Self {
        Self {
            name,
            kind: StdExportKind::TypeAndValue,
            identity,
            type_arguments: Some((required, total)),
            type_parameter_names: &[],
            constructible: false,
            enum_members: Some(members),
        }
    }
}

pub const PRELUDE_VALUES: &[&str] = &["Number", "String", "Boolean", "BigInt", "Symbol", "Object"];
pub const PRELUDE_TYPES: &[&str] = PRELUDE_VALUES;
pub const LANGUAGE_TYPES: &[&str] = &["unknown", "never", "void", "null", "undefined"];

const OPERATOR_PROTOCOLS: &[&str] = &[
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

const INTERFACE_NAMES: &[&str] = &[
    "NumberFormatOptions",
    "StringCollationOptions",
    "StringRawTemplate",
    "StringReplacementCallback",
    "RegExpGroups",
    "RegExpReplacementCallback",
    "Disposable",
    "Cloneable",
    "Hashable",
    "Iterator",
    "Iterable",
    "Generator",
    "IndexedArraySource",
    "ReadonlyArray",
    "ReadonlyMap",
    "ReadonlySet",
    "ReadonlySetLike",
    "ArrayLike",
    "TypedArrayFromMapper",
    "TypedArrayCallback",
    "TypedArrayReducer",
    "TypedArrayComparator",
    "TypedArrayIterator",
    "Uint8ArrayDecodeResult",
    "TextEncoderEncodeIntoResult",
];

pub fn is_interface_name(name: &str) -> bool {
    OPERATOR_PROTOCOLS.contains(&name) || INTERFACE_NAMES.contains(&name)
}

pub(crate) fn core_export_uses_declaration(name: &str) -> bool {
    PRELUDE_VALUES.contains(&name)
        || matches!(
            name,
            "Error"
                | "EvalError"
                | "RangeError"
                | "ReferenceError"
                | "SyntaxError"
                | "TypeError"
                | "URIError"
                | "ModuleLoadError"
                | "SuppressedError"
                | "AggregateError"
                | "RegExp"
                | "RegExpMatchIndices"
                | "RegExpMatch"
                | "WeakRef"
                | "AnnotationRetention"
        )
        || (is_interface_name(name) && !OPERATOR_PROTOCOLS.contains(&name))
}

const ORDERING_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Less", 0),
    StdEnumMember::number("Equal", 1),
    StdEnumMember::number("Greater", 2),
    StdEnumMember::number("Unordered", 3),
];

const AWAITABLE_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::transparent("T", "T"),
    StdEnumMember::transparent("Promise", "Promise<T, E>"),
];

const PROMISE_SETTLED_RESULT_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Fulfilled", &[StdEnumField::new("value", "T")]),
    StdEnumMember::tagged("Rejected", &[StdEnumField::new("reason", "E")]),
];

const UNION_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::transparent("A", "A"),
    StdEnumMember::transparent("B", "B"),
];

const OPTIONAL_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::transparent("T", "T"),
    StdEnumMember::transparent("Undefined", "undefined"),
];

const NULLABLE_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::transparent("T", "T"),
    StdEnumMember::transparent("Null", "null"),
];

const NULLISH_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::transparent("T", "T"),
    StdEnumMember::transparent("Null", "null"),
    StdEnumMember::transparent("Undefined", "undefined"),
];

const ITERATOR_RESULT_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Yield", &[StdEnumField::new("value", "T")]),
    StdEnumMember::tagged("Done", &[StdEnumField::new("value", "R")]),
];

const EVALUATION_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::string("CompileTime", "compile-time"),
    StdEnumMember::string("Runtime", "runtime"),
];

const PLATFORM_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::string("Windows", "windows"),
    StdEnumMember::string("MacOS", "macos"),
    StdEnumMember::string("Linux", "linux"),
    StdEnumMember::string("Android", "android"),
    StdEnumMember::string("IOS", "ios"),
    StdEnumMember::string("HarmonyOS", "harmonyos"),
    StdEnumMember::string("OpenHarmony", "openharmony"),
    StdEnumMember::string("FreeBSD", "freebsd"),
];

const ARCHITECTURE_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::string("X64", "x64"),
    StdEnumMember::string("ARM64", "arm64"),
    StdEnumMember::string("X86", "x86"),
    StdEnumMember::string("ARM", "arm"),
    StdEnumMember::string("RISCV64", "riscv64"),
    StdEnumMember::string("WASM32", "wasm32"),
    StdEnumMember::string("WASM64", "wasm64"),
];

const ANNOTATION_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("ClassDeclaration", 0),
    StdEnumMember::number("ClassMethodDeclaration", 1),
    StdEnumMember::number("ClassMethodParameterDeclaration", 2),
    StdEnumMember::number("ClassGetterDeclaration", 3),
    StdEnumMember::number("ClassSetterDeclaration", 4),
    StdEnumMember::number("ClassFieldDeclaration", 5),
    StdEnumMember::number("InterfaceDeclaration", 6),
    StdEnumMember::number("InterfaceMethodDeclaration", 7),
    StdEnumMember::number("InterfaceMethodParameterDeclaration", 8),
    StdEnumMember::number("InterfaceGetterDeclaration", 9),
    StdEnumMember::number("InterfaceSetterDeclaration", 10),
    StdEnumMember::number("InterfaceFieldDeclaration", 11),
    StdEnumMember::number("EnumDeclaration", 12),
    StdEnumMember::number("FunctionDeclaration", 13),
    StdEnumMember::number("FunctionParameterDeclaration", 14),
];

const RETENTION_POLICY_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::string("Source", "source"),
    StdEnumMember::string("Binary", "binary"),
    StdEnumMember::string("Runtime", "runtime"),
];

const ARRAY_MEMBERS: &[StdMember] = &[
    StdMember::method(
        "at",
        "at(index: Number): Optional<T>",
        &["index: Number"],
        "Optional<T>",
    ),
    StdMember::property("length", "readonly length: Number", "Number", true),
    StdMember::method("iterator", "iterator(): Iterator<T>", &[], "Iterator<T>"),
    StdMember::method("pop", "pop(): Optional<T>", &[], "Optional<T>"),
    StdMember::method(
        "push",
        "push(...items: T[]): Number",
        &["...items: T[]"],
        "Number",
    ),
];

const ARRAY_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Array",
    type_parameters: &["T"],
    index_read: Some("T"),
    bases: &["IndexReadable", "IndexWritable"],
    members: ARRAY_MEMBERS,
};

const MAP_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Nullable<Iterable<readonly [K, V], R>>)",
        &["iterable?: Nullable<Iterable<readonly [K, V], R>>"],
    ),
    StdMember::property("size", "readonly size: Number", "Number", true),
    StdMember::method("clear", "clear(): void", &[], "void"),
    StdMember::method("delete", "delete(key: K): Boolean", &["key: K"], "Boolean"),
    StdMember::method(
        "get",
        "get(key: K): Optional<V>",
        &["key: K"],
        "Optional<V>",
    ),
    StdMember::method("has", "has(key: K): Boolean", &["key: K"], "Boolean"),
    StdMember::method(
        "set",
        "set(key: K, value: V): Map<K, V>",
        &["key: K", "value: V"],
        "Map<K, V>",
    ),
];

const MAP_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Map",
    type_parameters: &["K", "V"],
    index_read: Some("Optional<V>"),
    bases: &[],
    members: MAP_MEMBERS,
};

const SET_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Nullable<Iterable<T, R>>)",
        &["iterable?: Nullable<Iterable<T, R>>"],
    ),
    StdMember::property("size", "readonly size: Number", "Number", true),
    StdMember::method("add", "add(value: T): Set<T>", &["value: T"], "Set<T>"),
    StdMember::method("clear", "clear(): void", &[], "void"),
    StdMember::method(
        "delete",
        "delete(value: T): Boolean",
        &["value: T"],
        "Boolean",
    ),
    StdMember::method("has", "has(value: T): Boolean", &["value: T"], "Boolean"),
];

const SET_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Set",
    type_parameters: &["T"],
    index_read: None,
    bases: &[],
    members: SET_MEMBERS,
};

const STRING_MEMBERS: &[StdMember] = &[
    StdMember::property("length", "readonly length: Number", "Number", true),
    StdMember::method(
        "codeUnits",
        "codeUnits(): Iterable<Number>",
        &[],
        "Iterable<Number>",
    ),
    StdMember::method(
        "codePoints",
        "codePoints(): Iterable<String>",
        &[],
        "Iterable<String>",
    ),
    StdMember::method(
        "graphemes",
        "graphemes(): Iterable<String>",
        &[],
        "Iterable<String>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): Iterator<String>",
        &[],
        "Iterator<String>",
    ),
];

const STRING_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "String",
    type_parameters: &[],
    index_read: Some("String"),
    bases: &[],
    members: STRING_MEMBERS,
};

const OBJECT_MEMBERS: &[StdMember] = &[
    StdMember::static_method(
        "assign",
        "assign<T extends Object>(target: T, ...sources: Object[]): T",
        &["target: T", "...sources: Object[]"],
        "T",
    ),
    StdMember::static_method(
        "entries",
        "entries(target: Object): Array<[String, unknown]>",
        &["target: Object"],
        "Array<[String, unknown]>",
    ),
    StdMember::static_method(
        "hasOwn",
        "hasOwn(target: Object, key: Union<String, Symbol>): Boolean",
        &["target: Object", "key: Union<String, Symbol>"],
        "Boolean",
    ),
    StdMember::static_method(
        "is",
        "is(a: unknown, b: unknown): Boolean",
        &["a: unknown", "b: unknown"],
        "Boolean",
    ),
    StdMember::static_method(
        "keys",
        "keys(target: Object): Array<String>",
        &["target: Object"],
        "Array<String>",
    ),
    StdMember::static_method(
        "values",
        "values(target: Object): Array<unknown>",
        &["target: Object"],
        "Array<unknown>",
    ),
];

const OBJECT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Object",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: OBJECT_MEMBERS,
};

const WEAK_REF_MEMBERS: &[StdMember] = &[
    StdMember::constructor("constructor(target: T)", &["target: T"]),
    StdMember::method("deref", "deref(): Optional<T>", &[], "Optional<T>"),
];

const WEAK_REF_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "WeakRef",
    type_parameters: &["T extends Object"],
    index_read: None,
    bases: &[],
    members: WEAK_REF_MEMBERS,
};

const SUPPRESSED_ERROR_MEMBERS: &[StdMember] = &[
    StdMember::property("error", "readonly error: E", "E", true),
    StdMember::property("suppressed", "readonly suppressed: S", "S", true),
    StdMember::constructor(
        "constructor(error: E, suppressed: S)",
        &["error: E", "suppressed: S"],
    ),
];

const SUPPRESSED_ERROR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "SuppressedError",
    type_parameters: &["E extends Error = Error", "S extends Error = Error"],
    index_read: None,
    bases: &["Error"],
    members: SUPPRESSED_ERROR_MEMBERS,
};

const ABORT_SIGNAL_MEMBERS: &[StdMember] = &[
    StdMember::property("aborted", "readonly aborted: Boolean", "Boolean", true),
    StdMember::property(
        "reason",
        "readonly reason: Optional<Error>",
        "Optional<Error>",
        true,
    ),
];

const ABORT_SIGNAL_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/async",
    name: "AbortSignal",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: ABORT_SIGNAL_MEMBERS,
};

const ABORT_CONTROLLER_MEMBERS: &[StdMember] = &[
    StdMember::constructor("constructor()", &[]),
    StdMember::property(
        "signal",
        "readonly signal: AbortSignal",
        "AbortSignal",
        true,
    ),
    StdMember::method(
        "abort",
        "abort(reason?: Error): void",
        &["reason?: Error"],
        "void",
    ),
    StdMember::method("dispose", "dispose(): void", &[], "void"),
];

const ABORT_CONTROLLER_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/async",
    name: "AbortController",
    type_parameters: &[],
    index_read: None,
    bases: &["Disposable"],
    members: ABORT_CONTROLLER_MEMBERS,
};

const PROMISE_MEMBERS: &[StdMember] = &[
    StdMember::static_method(
        "resolve",
        "resolve<T = void, E extends Error = never>(value?: Awaitable<T, E>): Promise<T, E>",
        &["value?: Awaitable<T, E>"],
        "Promise<T, E>",
    ),
    StdMember::static_method(
        "reject",
        "reject<T = never, E extends Error = never>(reason: E): Promise<T, E>",
        &["reason: E"],
        "Promise<T, E>",
    ),
    StdMember::static_method(
        "all",
        "all<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<T>, E>",
        &["values: Array<Promise<T, E>>"],
        "Promise<Array<T>, E>",
    ),
    StdMember::static_method(
        "allSettled",
        "allSettled<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<PromiseSettledResult<T, E>>, never>",
        &["values: Array<Promise<T, E>>"],
        "Promise<Array<PromiseSettledResult<T, E>>, never>",
    ),
    StdMember::static_method(
        "any",
        "any<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>",
        &["values: Array<Promise<T, E>>"],
        "Promise<T, E>",
    ),
    StdMember::static_method(
        "race",
        "race<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>",
        &["values: Array<Promise<T, E>>"],
        "Promise<T, E>",
    ),
    StdMember::method(
        "then",
        "then<U = T, F extends Error = never>(onFulfilled?: (value: T) => Awaitable<U, F>, onRejected?: (reason: E) => Awaitable<U, F>): Promise<U, Union<E, F>>",
        &[
            "onFulfilled?: (value: T) => Awaitable<U, F>",
            "onRejected?: (reason: E) => Awaitable<U, F>",
        ],
        "Promise<U, Union<E, F>>",
    ),
    StdMember::method(
        "catch",
        "catch<U = T, F extends Error = never>(onRejected: (reason: E) => Awaitable<U, F>): Promise<U, F>",
        &["onRejected: (reason: E) => Awaitable<U, F>"],
        "Promise<U, F>",
    ),
    StdMember::method(
        "finally",
        "finally<F extends Error = never>(onFinally?: () => Awaitable<void, F>): Promise<T, Union<E, F>>",
        &["onFinally?: () => Awaitable<void, F>"],
        "Promise<T, Union<E, F>>",
    ),
];

const PROMISE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/async",
    name: "Promise",
    type_parameters: &["T", "E extends Error = never"],
    index_read: None,
    bases: &[],
    members: PROMISE_MEMBERS,
};

const ITERATOR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Iterator",
    type_parameters: &[
        "T",
        "R = void",
        "Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>",
    ],
    index_read: None,
    bases: &[],
    members: &[StdMember::method("next", "next(): Output", &[], "Output")],
};

const ITERABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Iterable",
    type_parameters: &[
        "T",
        "R = void",
        "Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>",
    ],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "iterator",
        "iterator(): Iterator<T, R, Output>",
        &[],
        "Iterator<T, R, Output>",
    )],
};

const GENERATOR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Generator",
    type_parameters: &[
        "T",
        "R = void",
        "Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>",
    ],
    index_read: None,
    bases: &["Iterator", "Iterable", "Disposable"],
    members: &[StdMember::method("dispose", "dispose(): void", &[], "void")],
};

const CONSTRUCTOR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Constructor",
    type_parameters: &["T", "P extends unknown[] = []"],
    index_read: None,
    bases: &[],
    members: &[StdMember {
        name: "new",
        return_type: Some("T"),
        ..StdMember::constructor("new (...args: P): T", &["...args: P"])
    }],
};

const DISPOSABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Disposable",
    type_parameters: &["R extends Awaitable<void, Error> = Awaitable<void, Error>"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method("dispose", "dispose(): R", &[], "R")],
};

const HASHABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Hashable",
    type_parameters: &[],
    index_read: None,
    bases: &["Equatable"],
    members: &[StdMember::method(
        "hashCode",
        "hashCode(): Number",
        &[],
        "Number",
    )],
};

const CLONEABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Cloneable",
    type_parameters: &["Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method("clone", "clone(): Output", &[], "Output")],
};

const ADDITION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Addition",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "add",
        "add(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const SUBTRACTION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Subtraction",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "subtract",
        "subtract(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const MULTIPLICATION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Multiplication",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "multiply",
        "multiply(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const DIVISION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Division",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "divide",
        "divide(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const REMAINDER_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Remainder",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "remainder",
        "remainder(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const EXPONENTIATION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Exponentiation",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "exponentiate",
        "exponentiate(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const BITWISE_AND_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "BitwiseAnd",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "bitwiseAnd",
        "bitwiseAnd(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const BITWISE_OR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "BitwiseOr",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "bitwiseOr",
        "bitwiseOr(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const BITWISE_XOR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "BitwiseXor",
    type_parameters: &["Operand = this", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "bitwiseXor",
        "bitwiseXor(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const LEFT_SHIFT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "LeftShift",
    type_parameters: &["Operand = Number", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "leftShift",
        "leftShift(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const RIGHT_SHIFT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "RightShift",
    type_parameters: &["Operand = Number", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "rightShift",
        "rightShift(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const UNSIGNED_RIGHT_SHIFT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "UnsignedRightShift",
    type_parameters: &["Operand = Number", "Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "unsignedRightShift",
        "unsignedRightShift(operand: Operand): Output",
        &["operand: Operand"],
        "Output",
    )],
};

const POSITIVE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Positive",
    type_parameters: &["Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "positive",
        "positive(): Output",
        &[],
        "Output",
    )],
};

const NEGATION_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Negation",
    type_parameters: &["Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "negate",
        "negate(): Output",
        &[],
        "Output",
    )],
};

const LOGICAL_NOT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "LogicalNot",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: &[StdMember::method("not", "not(): Boolean", &[], "Boolean")],
};

const BITWISE_NOT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "BitwiseNot",
    type_parameters: &["Output = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "bitwiseNot",
        "bitwiseNot(): Output",
        &[],
        "Output",
    )],
};

const EQUATABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Equatable",
    type_parameters: &["Operand = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "equals",
        "equals(operand: Operand): Boolean",
        &["operand: Operand"],
        "Boolean",
    )],
};

const COMPARABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "Comparable",
    type_parameters: &["Operand = this"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "compareTo",
        "compareTo(operand: Operand): Ordering",
        &["operand: Operand"],
        "Ordering",
    )],
};

const INDEX_READABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "IndexReadable",
    type_parameters: &["Index", "Output"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "get",
        "get(index: Index): Output",
        &["index: Index"],
        "Output",
    )],
};

const INDEX_WRITABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/operator",
    name: "IndexWritable",
    type_parameters: &["Index", "Value"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method(
        "set",
        "set(index: Index, value: Value): void",
        &["index: Index", "value: Value"],
        "void",
    )],
};

pub const STD_MEMBER_CONTRACTS: &[StdTypeContract] = &[
    ARRAY_CONTRACT,
    MAP_CONTRACT,
    SET_CONTRACT,
    STRING_CONTRACT,
    OBJECT_CONTRACT,
    WEAK_REF_CONTRACT,
    SUPPRESSED_ERROR_CONTRACT,
    ABORT_CONTROLLER_CONTRACT,
    ABORT_SIGNAL_CONTRACT,
    PROMISE_CONTRACT,
    ITERATOR_CONTRACT,
    ITERABLE_CONTRACT,
    GENERATOR_CONTRACT,
    CONSTRUCTOR_CONTRACT,
    DISPOSABLE_CONTRACT,
    HASHABLE_CONTRACT,
    CLONEABLE_CONTRACT,
    ADDITION_CONTRACT,
    SUBTRACTION_CONTRACT,
    MULTIPLICATION_CONTRACT,
    DIVISION_CONTRACT,
    REMAINDER_CONTRACT,
    EXPONENTIATION_CONTRACT,
    BITWISE_AND_CONTRACT,
    BITWISE_OR_CONTRACT,
    BITWISE_XOR_CONTRACT,
    LEFT_SHIFT_CONTRACT,
    RIGHT_SHIFT_CONTRACT,
    UNSIGNED_RIGHT_SHIFT_CONTRACT,
    POSITIVE_CONTRACT,
    NEGATION_CONTRACT,
    LOGICAL_NOT_CONTRACT,
    BITWISE_NOT_CONTRACT,
    EQUATABLE_CONTRACT,
    COMPARABLE_CONTRACT,
    INDEX_READABLE_CONTRACT,
    INDEX_WRITABLE_CONTRACT,
];

const STD_EXPORTS: &[StdExport] = &[
    StdExport::type_and_value("Number"),
    StdExport::type_only("NumberFormatOptions"),
    StdExport::type_and_value("String"),
    StdExport::type_only("StringCollationOptions"),
    StdExport::type_only("StringRawTemplate"),
    StdExport::type_only("StringReplacementCallback"),
    StdExport::type_and_value("Boolean"),
    StdExport::type_and_value("BigInt"),
    StdExport::type_and_value("Symbol"),
    StdExport::type_and_value("Object"),
    StdExport::class("Error"),
    StdExport::generic_class("EvalError", 0, 0),
    StdExport::generic_class("RangeError", 0, 0),
    StdExport::generic_class("ReferenceError", 0, 0),
    StdExport::generic_class("SyntaxError", 0, 0),
    StdExport::generic_class("TypeError", 0, 0),
    StdExport::generic_class("URIError", 0, 0),
    StdExport::generic_class("ModuleLoadError", 0, 0),
    StdExport::generic_class("SuppressedError", 0, 2),
    StdExport::class("AggregateError"),
    StdExport::class("RegExp"),
    StdExport::type_only_with_arity("RegExpGroups", 1, 1),
    StdExport::type_only("RegExpMatchRange"),
    StdExport::type_and_value("RegExpMatchIndices"),
    StdExport::type_and_value("RegExpMatch"),
    StdExport::type_only("RegExpReplacementArgument"),
    StdExport::type_only("RegExpReplacementCallback"),
    StdExport::generic_class("WeakRef", 1, 1),
    StdExport::enumeration_with_parameters("Union", 2, 2, UNION_MEMBERS, &["A", "B"]),
    StdExport::type_and_value_with_arity("Intersection", 2, 2),
    StdExport::enumeration_with_parameters("Optional", 1, 1, OPTIONAL_MEMBERS, &["T"]),
    StdExport::enumeration_with_parameters("Nullable", 1, 1, NULLABLE_MEMBERS, &["T"]),
    StdExport::enumeration_with_parameters("Nullish", 1, 1, NULLISH_MEMBERS, &["T"]),
    StdExport::type_only_with_arity("Constructor", 1, 2),
    StdExport::type_only_with_arity("InstanceType", 1, 1),
    StdExport::type_only_with_arity("ConstructorParameters", 1, 1),
    StdExport::type_only_with_arity("Disposable", 0, 1),
    StdExport::type_only_with_arity("Cloneable", 0, 1),
    StdExport::type_only("Hashable"),
    StdExport::enumeration("AnnotationTarget", 0, 0, ANNOTATION_TARGET_MEMBERS),
    StdExport::enumeration("RetentionPolicy", 0, 0, RETENTION_POLICY_MEMBERS),
    StdExport::enumeration_alias(
        "AnnotationRetention",
        "RetentionPolicy",
        0,
        0,
        RETENTION_POLICY_MEMBERS,
    ),
    StdExport::enumeration("EvaluationTarget", 0, 0, EVALUATION_TARGET_MEMBERS),
    StdExport::enumeration("PlatformTarget", 0, 0, PLATFORM_TARGET_MEMBERS),
    StdExport::enumeration("ArchitectureTarget", 0, 0, ARCHITECTURE_TARGET_MEMBERS),
    StdExport::meta_annotation("Target", "std:MetaAnnotation.Target"),
    StdExport::meta_annotation("Retention", "std:MetaAnnotation.Retention"),
    StdExport::meta_annotation("Repeatable", "std:MetaAnnotation.Repeatable"),
    StdExport::meta_annotation("Inherited", "std:MetaAnnotation.Inherited"),
    StdExport::builtin_macro("Transparent", "std:BuiltinMacro.Transparent"),
    StdExport::builtin_macro("Evaluation", "std:BuiltinMacro.Evaluation"),
    StdExport::builtin_macro("Platform", "std:BuiltinMacro.Platform"),
    StdExport::builtin_macro("Architecture", "std:BuiltinMacro.Architecture"),
];

const OPERATOR_EXPORTS: &[StdExport] = &[
    StdExport::type_only_with_arity("Addition", 0, 2),
    StdExport::type_only_with_arity("Subtraction", 0, 2),
    StdExport::type_only_with_arity("Multiplication", 0, 2),
    StdExport::type_only_with_arity("Division", 0, 2),
    StdExport::type_only_with_arity("Remainder", 0, 2),
    StdExport::type_only_with_arity("Exponentiation", 0, 2),
    StdExport::type_only_with_arity("BitwiseAnd", 0, 2),
    StdExport::type_only_with_arity("BitwiseOr", 0, 2),
    StdExport::type_only_with_arity("BitwiseXor", 0, 2),
    StdExport::type_only_with_arity("LeftShift", 0, 2),
    StdExport::type_only_with_arity("RightShift", 0, 2),
    StdExport::type_only_with_arity("UnsignedRightShift", 0, 2),
    StdExport::type_only_with_arity("Positive", 0, 1),
    StdExport::type_only_with_arity("Negation", 0, 1),
    StdExport::type_only("LogicalNot"),
    StdExport::type_only_with_arity("BitwiseNot", 0, 1),
    StdExport::type_only_with_arity("IndexReadable", 2, 2),
    StdExport::type_only_with_arity("IndexWritable", 2, 2),
    StdExport::type_only_with_arity("Equatable", 0, 1),
    StdExport::type_only_with_arity("Comparable", 0, 1),
    StdExport::enumeration("Ordering", 0, 0, ORDERING_MEMBERS),
];

const COLLECTION_EXPORTS: &[StdExport] = &[
    StdExport::generic_class("Array", 1, 1),
    StdExport::type_only_with_arity("IndexedArraySource", 1, 1),
    StdExport::type_only_with_arity("ReadonlyArray", 1, 1),
    StdExport::generic_class("Map", 2, 2),
    StdExport::type_only_with_arity("ReadonlyMap", 2, 2),
    StdExport::generic_class("Set", 1, 1),
    StdExport::type_only_with_arity("ReadonlySet", 1, 1),
    StdExport::type_only_with_arity("ReadonlySetLike", 1, 1),
    StdExport::type_and_value_with_arity("Iterator", 1, 3),
    StdExport::type_only_with_arity("Iterable", 1, 3),
    StdExport::type_only_with_arity("Generator", 1, 3),
    StdExport::type_only_with_arity("IteratorObject", 1, 2),
    StdExport::enumeration_with_parameters(
        "IteratorResult",
        1,
        2,
        ITERATOR_RESULT_MEMBERS,
        &["T", "R = void"],
    ),
];

const ASYNC_EXPORTS: &[StdExport] = &[
    StdExport::generic_class("Promise", 1, 2),
    StdExport::type_only_with_arity("PromiseCallback", 1, 2),
    StdExport::type_only_with_arity("PromiseResolve", 1, 2),
    StdExport::type_only_with_arity("PromiseReject", 1, 1),
    StdExport::type_only_with_arity("PromiseExecutor", 1, 2),
    StdExport::type_only_with_arity("PromiseWithResolvers", 1, 2),
    StdExport::enumeration_with_parameters(
        "Awaitable",
        1,
        2,
        AWAITABLE_MEMBERS,
        &["T", "E extends Error = never"],
    ),
    StdExport::enumeration_with_parameters(
        "PromiseSettledResult",
        1,
        2,
        PROMISE_SETTLED_RESULT_MEMBERS,
        &["T", "E extends Error = never"],
    ),
    StdExport::type_only_with_arity("Awaited", 1, 1),
    StdExport::type_only_with_arity("AwaitedError", 1, 1),
    StdExport::class("AbortController"),
    StdExport::type_and_value("AbortSignal"),
    StdExport::type_only_with_arity("TimerCallback", 0, 1),
    StdExport::value("setTimeout"),
    StdExport::value("clearTimeout"),
    StdExport::value("setInterval"),
    StdExport::value("clearInterval"),
];

const BINARY_EXPORTS: &[StdExport] = &[
    StdExport::type_only("ArrayBufferLike"),
    StdExport::class("ArrayBufferOptions"),
    StdExport::class("ArrayBuffer"),
    StdExport::class("SharedArrayBuffer"),
    StdExport::type_only("ArrayBufferView"),
    StdExport::class("DataView"),
    StdExport::type_only("TypedArrayElement"),
    StdExport::type_only_with_arity("ArrayLike", 1, 1),
    StdExport::type_only_with_arity("TypedArraySetSource", 1, 1),
    StdExport::type_only_with_arity("TypedArraySource", 1, 1),
    StdExport::type_only_with_arity("TypedArrayFromMapper", 2, 2),
    StdExport::type_only_with_arity("TypedArrayCallback", 3, 3),
    StdExport::type_only_with_arity("TypedArrayReducer", 3, 3),
    StdExport::type_only_with_arity("TypedArrayComparator", 1, 1),
    StdExport::type_only_with_arity("TypedArrayIterator", 1, 1),
    StdExport::type_only_with_arity("TypedArray", 2, 2),
    StdExport::class("Int8Array"),
    StdExport::class("Uint8Array"),
    StdExport::class("Uint8ClampedArray"),
    StdExport::class("Int16Array"),
    StdExport::class("Uint16Array"),
    StdExport::class("Int32Array"),
    StdExport::class("Uint32Array"),
    StdExport::class("Float16Array"),
    StdExport::class("Float32Array"),
    StdExport::class("Float64Array"),
    StdExport::class("BigInt64Array"),
    StdExport::class("BigUint64Array"),
    StdExport::type_only("Base64Alphabet"),
    StdExport::type_only("Base64LastChunkHandling"),
    StdExport::class("Uint8ArrayFromBase64Options"),
    StdExport::class("Uint8ArrayToBase64Options"),
    StdExport::type_only("Uint8ArrayDecodeResult"),
    StdExport::type_only("AtomicNumberArray"),
    StdExport::type_only("AtomicBigIntArray"),
    StdExport::value("Atomics"),
    StdExport::type_only("AllowSharedBufferSource"),
    StdExport::type_only("TextEncoderEncodeIntoResult"),
    StdExport::class("TextEncoder"),
    StdExport::class("TextDecoderOptions"),
    StdExport::class("TextDecoder"),
    StdExport::value("Base64"),
];

const UTILS_EXPORTS: &[StdExport] = &[
    StdExport::value("Math"),
    StdExport::class("Date"),
    StdExport::value("JSON"),
    StdExport::value("console"),
];

const PROCESS_EXPORTS: &[StdExport] = &[StdExport::value("Console")];

pub fn is_ast_node_type_name(name: &str) -> bool {
    AST_NODE_TYPE_NAMES.contains(&name)
}

pub fn module_exports(specifier: &str) -> Option<&'static [StdExport]> {
    match specifier {
        "std" => Some(STD_EXPORTS),
        "std/operator" => Some(OPERATOR_EXPORTS),
        "std/collections" => Some(COLLECTION_EXPORTS),
        "std/async" => Some(ASYNC_EXPORTS),
        "std/binary" => Some(BINARY_EXPORTS),
        "std/utils" => Some(UTILS_EXPORTS),
        "std/ast" => Some(ast_exports()),
        "std/process" => Some(PROCESS_EXPORTS),
        _ => None,
    }
}

pub fn is_std_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

pub fn export(specifier: &str, name: &str) -> Option<StdExport> {
    module_exports(specifier)?
        .iter()
        .copied()
        .find(|export| export.name == name)
}

pub fn export_by_name(name: &str) -> Option<StdExport> {
    let core = [
        STD_EXPORTS,
        OPERATOR_EXPORTS,
        COLLECTION_EXPORTS,
        ASYNC_EXPORTS,
        BINARY_EXPORTS,
        UTILS_EXPORTS,
        PROCESS_EXPORTS,
    ]
    .into_iter()
    .flatten()
    .chain(ast_exports());
    core.copied().find(|export| export.name == name)
}

pub fn export_has_value(specifier: &str, name: &str) -> Option<bool> {
    export(specifier, name).map(|export| export.has_value())
}

pub fn export_has_type(specifier: &str, name: &str) -> Option<bool> {
    export(specifier, name).map(|export| export.has_type())
}

pub fn enum_members(specifier: &str, name: &str) -> Option<&'static [StdEnumMember]> {
    export(specifier, name)?.enum_members
}

pub fn enum_member(specifier: &str, name: &str, member: &str) -> Option<StdEnumMember> {
    enum_members(specifier, name)?
        .iter()
        .copied()
        .find(|candidate| candidate.name == member)
}

pub fn has_enum_member(specifier: &str, name: &str, member: &str) -> bool {
    enum_member(specifier, name, member).is_some()
}

pub fn is_constructor(name: &str) -> bool {
    let mut core = [
        STD_EXPORTS,
        OPERATOR_EXPORTS,
        COLLECTION_EXPORTS,
        ASYNC_EXPORTS,
        BINARY_EXPORTS,
        UTILS_EXPORTS,
        PROCESS_EXPORTS,
    ]
    .into_iter()
    .flatten()
    .chain(ast_exports());
    core.any(|export| export.name == name && export.constructible)
}

pub fn operator_protocols() -> &'static [&'static str] {
    OPERATOR_PROTOCOLS
}

pub fn type_contract(name: &str) -> Option<StdTypeContract> {
    STD_MEMBER_CONTRACTS
        .iter()
        .copied()
        .find(|contract| contract.name == name)
}

pub fn standard_type_bases(name: &str) -> &'static [&'static str] {
    match name {
        "EvalError" | "RangeError" | "ReferenceError" | "SyntaxError" | "TypeError"
        | "URIError" | "ModuleLoadError" | "AggregateError" => &["Error"],
        _ => type_contract(name)
            .map(|contract| contract.bases)
            .unwrap_or(&[]),
    }
}

pub fn type_contract_for_export(specifier: &str, name: &str) -> Option<StdTypeContract> {
    type_contract(name).filter(|contract| contract.specifier == specifier)
}

pub fn contract_ancestors(contract: StdTypeContract) -> Vec<StdTypeContract> {
    fn visit(contract: StdTypeContract, output: &mut Vec<StdTypeContract>) {
        if output.contains(&contract) {
            return;
        }
        output.push(contract);
        for base in contract.bases {
            if let Some(base) = type_contract(base) {
                visit(base, output);
            }
        }
    }

    let mut output = Vec::new();
    visit(contract, &mut output);
    output
}

pub fn contract_member(
    contract: StdTypeContract,
    name: &str,
    is_static: bool,
) -> Option<(StdTypeContract, StdMember)> {
    for current in contract_ancestors(contract) {
        if let Some(member) = current
            .members
            .iter()
            .copied()
            .find(|member| member.name == name && member.is_static == is_static)
        {
            return Some((current, member));
        }
    }
    None
}
