//! Canonical module layout for the v0.1.62 standard library.
//!
//! The frontend uses these tables for import validation and for assigning
//! type-argument arity to imported standard-library symbols. Runtime
//! implementations live outside the compiler.

mod ast;

pub(super) use ast::exports as ast_exports;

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

    const fn type_only(name: &'static str) -> Self {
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

    const fn type_only_with_arity(name: &'static str, required: usize, total: usize) -> Self {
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

    const fn value(name: &'static str) -> Self {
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

    const fn namespace(name: &'static str) -> Self {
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

    pub const fn builtin_macro(name: &'static str, identity: &'static str) -> Self {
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

    const fn meta_annotation(name: &'static str, identity: &'static str) -> Self {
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

    const fn type_and_value(name: &'static str) -> Self {
        Self::type_and_value_with_arity(name, 0, 0)
    }

    const fn type_and_value_with_arity(name: &'static str, required: usize, total: usize) -> Self {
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

    const fn class(name: &'static str) -> Self {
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

    const fn generic_class(name: &'static str, required: usize, total: usize) -> Self {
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
    "Callable",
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
        || matches!(name, "Error" | "AnnotationRetention")
        || (is_interface_name(name) && !OPERATOR_PROTOCOLS.contains(&name))
}

const ORDERING_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Less", 0),
    StdEnumMember::number("Equal", 1),
    StdEnumMember::number("Greater", 2),
    StdEnumMember::number("Unordered", 3),
];

const PROMISE_SETTLED_RESULT_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Fulfilled", &[StdEnumField::new("value", "T")]),
    StdEnumMember::tagged("Rejected", &[StdEnumField::new("reason", "E")]),
];

const ITERATOR_RESULT_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Yield", &[StdEnumField::new("value", "T")]),
    StdEnumMember::tagged("Done", &[StdEnumField::new("value", "R")]),
];

const EVALUATION_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("CompileTime", 0),
    StdEnumMember::number("Runtime", 1),
];

const PLATFORM_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Windows", 0),
    StdEnumMember::number("MacOS", 1),
    StdEnumMember::number("Linux", 2),
    StdEnumMember::number("Android", 3),
    StdEnumMember::number("IOS", 4),
    StdEnumMember::number("HarmonyOS", 5),
    StdEnumMember::number("OpenHarmony", 6),
    StdEnumMember::number("FreeBSD", 7),
];

const ARCHITECTURE_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("X64", 0),
    StdEnumMember::number("ARM64", 1),
    StdEnumMember::number("X86", 2),
    StdEnumMember::number("ARM", 3),
    StdEnumMember::number("RISCV64", 4),
    StdEnumMember::number("WASM32", 5),
    StdEnumMember::number("WASM64", 6),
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
    StdMember::constructor(
        "constructor()",
        &[],
    ),
    StdMember::static_method(
        "from",
        "from<T, R = void>(items: Iterable<T, R> | IndexedArraySource<T>, mapper?: undefined): Array<T>",
        &["items: Iterable<T, R> | IndexedArraySource<T>", "mapper?: undefined"],
        "Array<T>",
    ),
    StdMember::static_method(
        "fromAsync",
        "fromAsync<T, R = void, Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>>(items: Iterable<T, R, Output> | IndexedArraySource<T>, mapper?: undefined): Promise<Array<Awaited<T>>, Error>",
        &["items: Iterable<T, R, Output> | IndexedArraySource<T>", "mapper?: undefined"],
        "Promise<Array<Awaited<T>>, Error>",
    ),
    StdMember::static_method(
        "isArray",
        "isArray(arg: unknown): Boolean",
        &["arg: unknown"],
        "Boolean",
    ),
    StdMember::static_method(
        "of",
        "of<T = never>(...items: T[]): Array<T>",
        &["...items: T[]"],
        "Array<T>",
    ),
    StdMember::property(
        "length",
        "readonly length: Int",
        "Int",
        true,
    ),
    StdMember::method(
        "get",
        "get(index: Int): T",
        &["index: Int"],
        "T",
    ),
    StdMember::method(
        "set",
        "set(index: Int, value: T): void",
        &["index: Int", "value: T"],
        "void",
    ),
    StdMember::method(
        "at",
        "at(index: Int): Optional<T>",
        &["index: Int"],
        "Optional<T>",
    ),
    StdMember::method(
        "concat",
        "concat<U = never>(...items: U[]): Array<T | FlattenArrayElement<U>>",
        &["...items: U[]"],
        "Array<T | FlattenArrayElement<U>>",
    ),
    StdMember::method(
        "copyWithin",
        "copyWithin(target: Int, start?: Int, end?: Int): Array<T>",
        &["target: Int", "start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[Int, T]>",
        &[],
        "IteratorObject<[Int, T]>",
    ),
    StdMember::method(
        "every",
        "every(callback: ArrayCallback<T, Boolean, Array<T>>): Boolean",
        &["callback: ArrayCallback<T, Boolean, Array<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "fill",
        "fill(value: T, start?: Int, end?: Int): Array<T>",
        &["value: T", "start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "filter",
        "filter(callback: ArrayCallback<T, Boolean, Array<T>>): Array<T>",
        &["callback: ArrayCallback<T, Boolean, Array<T>>"],
        "Array<T>",
    ),
    StdMember::method(
        "find",
        "find(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Optional<T>",
        &["predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findIndex",
        "findIndex(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Int",
        &["predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>"],
        "Int",
    ),
    StdMember::method(
        "findLast",
        "findLast(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Optional<T>",
        &["predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findLastIndex",
        "findLastIndex(predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>): Int",
        &["predicate: ArrayCallback<Optional<T>, Boolean, Array<T>>"],
        "Int",
    ),
    StdMember::method(
        "flat",
        "flat(): Array<FlattenArrayElement<T>>",
        &[],
        "Array<FlattenArrayElement<T>>",
    ),
    StdMember::method(
        "flatMap",
        "flatMap<U>(mapper: ArrayCallback<T, U, Array<T>>): Array<FlattenArrayElement<U>>",
        &["mapper: ArrayCallback<T, U, Array<T>>"],
        "Array<FlattenArrayElement<U>>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: ArrayCallback<T, void, Array<T>>): void",
        &["callback: ArrayCallback<T, void, Array<T>>"],
        "void",
    ),
    StdMember::method(
        "includes",
        "includes(searchElement: unknown, fromIndex?: Int): Boolean",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "indexOf",
        "indexOf(searchElement: unknown, fromIndex?: Int): Int",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "join",
        "join(separator?: String): String",
        &["separator?: String"],
        "String",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<Int>",
        &[],
        "IteratorObject<Int>",
    ),
    StdMember::method(
        "lastIndexOf",
        "lastIndexOf(searchElement: unknown, fromIndex?: Int): Int",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "map",
        "map<U>(callback: ArrayCallback<T, U, Array<T>>): Array<U>",
        &["callback: ArrayCallback<T, U, Array<T>>"],
        "Array<U>",
    ),
    StdMember::method(
        "pop",
        "pop(): Optional<T>",
        &[],
        "Optional<T>",
    ),
    StdMember::method(
        "push",
        "push(...items: T[]): Int",
        &["...items: T[]"],
        "Int",
    ),
    StdMember::method(
        "reduce",
        "reduce(callback: ArrayReducer<T, T, Array<T>>): T",
        &["callback: ArrayReducer<T, T, Array<T>>"],
        "T",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight(callback: ArrayReducer<T, T, Array<T>>): T",
        &["callback: ArrayReducer<T, T, Array<T>>"],
        "T",
    ),
    StdMember::method(
        "reverse",
        "reverse(): Array<T>",
        &[],
        "Array<T>",
    ),
    StdMember::method(
        "shift",
        "shift(): Optional<T>",
        &[],
        "Optional<T>",
    ),
    StdMember::method(
        "slice",
        "slice(start?: Int, end?: Int): Array<T>",
        &["start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "some",
        "some(callback: ArrayCallback<T, Boolean, Array<T>>): Boolean",
        &["callback: ArrayCallback<T, Boolean, Array<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "sort",
        "sort(comparator?: ArrayComparator<T>): Array<T>",
        &["comparator?: ArrayComparator<T>"],
        "Array<T>",
    ),
    StdMember::method(
        "splice",
        "splice(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "toReversed",
        "toReversed(): Array<T>",
        &[],
        "Array<T>",
    ),
    StdMember::method(
        "toSorted",
        "toSorted(comparator?: ArrayComparator<T>): Array<T>",
        &["comparator?: ArrayComparator<T>"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "toString",
        "toString(): String",
        &[],
        "String",
    ),
    StdMember::method(
        "unshift",
        "unshift(...items: T[]): Int",
        &["...items: T[]"],
        "Int",
    ),
    StdMember::method(
        "values",
        "values(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "with",
        "with<U>(index: Int, value: U): Array<T | U>",
        &["index: Int", "value: U"],
        "Array<T | U>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): Iterator<T>",
        &[],
        "Iterator<T>",
    ),
];

const ARRAY_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Array",
    type_parameters: &["T"],
    index_read: Some("T"),
    bases: &["IndexReadable", "IndexWritable", "ReadonlyArray"],
    members: ARRAY_MEMBERS,
};

const MAP_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Nullable<Iterable<readonly [K, V], R>>)",
        &["iterable?: Nullable<Iterable<readonly [K, V], R>>"],
    ),
    StdMember::static_method(
        "groupBy",
        "groupBy<T, Key, R = void>(items: Iterable<T, R>, callback: IndexedCallback<T, Key>): Map<Key, Array<T>>",
        &["items: Iterable<T, R>", "callback: IndexedCallback<T, Key>"],
        "Map<Key, Array<T>>",
    ),
    StdMember::property(
        "size",
        "readonly size: Int",
        "Int",
        true,
    ),
    StdMember::method(
        "clear",
        "clear(): void",
        &[],
        "void",
    ),
    StdMember::method(
        "delete",
        "delete(key: K): Boolean",
        &["key: K"],
        "Boolean",
    ),
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[K, V]>",
        &[],
        "IteratorObject<[K, V]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: MapCallback<K, V, Map<K, V>>): void",
        &["callback: MapCallback<K, V, Map<K, V>>"],
        "void",
    ),
    StdMember::method(
        "get",
        "get(key: K): Optional<V>",
        &["key: K"],
        "Optional<V>",
    ),
    StdMember::method(
        "getOrInsert",
        "getOrInsert(key: K, value: V): V",
        &["key: K", "value: V"],
        "V",
    ),
    StdMember::method(
        "getOrInsertComputed",
        "getOrInsertComputed(key: K, callback: MapInitializer<K, V>): V",
        &["key: K", "callback: MapInitializer<K, V>"],
        "V",
    ),
    StdMember::method(
        "has",
        "has(key: K): Boolean",
        &["key: K"],
        "Boolean",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<K>",
        &[],
        "IteratorObject<K>",
    ),
    StdMember::method(
        "set",
        "set(key: K, value: V): Map<K, V>",
        &["key: K", "value: V"],
        "Map<K, V>",
    ),
    StdMember::method(
        "values",
        "values(): IteratorObject<V>",
        &[],
        "IteratorObject<V>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): IteratorObject<[K, V]>",
        &[],
        "IteratorObject<[K, V]>",
    ),
];

const MAP_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Map",
    type_parameters: &["K", "V"],
    index_read: Some("Optional<V>"),
    bases: &["ReadonlyMap"],
    members: MAP_MEMBERS,
};

const SET_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Nullable<Iterable<T, R>>)",
        &["iterable?: Nullable<Iterable<T, R>>"],
    ),
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method("add", "add(value: T): Set<T>", &["value: T"], "Set<T>"),
    StdMember::method("clear", "clear(): void", &[], "void"),
    StdMember::method(
        "delete",
        "delete(value: T): Boolean",
        &["value: T"],
        "Boolean",
    ),
    StdMember::method(
        "difference",
        "difference(other: ReadonlySetLike<T>): Set<T>",
        &["other: ReadonlySetLike<T>"],
        "Set<T>",
    ),
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[T, T]>",
        &[],
        "IteratorObject<[T, T]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: SetCallback<T, Set<T>>): void",
        &["callback: SetCallback<T, Set<T>>"],
        "void",
    ),
    StdMember::method("has", "has(value: T): Boolean", &["value: T"], "Boolean"),
    StdMember::method(
        "intersection",
        "intersection(other: ReadonlySetLike<T>): Set<T>",
        &["other: ReadonlySetLike<T>"],
        "Set<T>",
    ),
    StdMember::method(
        "isDisjointFrom",
        "isDisjointFrom(other: ReadonlySetLike<T>): Boolean",
        &["other: ReadonlySetLike<T>"],
        "Boolean",
    ),
    StdMember::method(
        "isSubsetOf",
        "isSubsetOf(other: ReadonlySetLike<T>): Boolean",
        &["other: ReadonlySetLike<T>"],
        "Boolean",
    ),
    StdMember::method(
        "isSupersetOf",
        "isSupersetOf<U>(other: ReadonlySetLike<U>): Boolean",
        &["other: ReadonlySetLike<U>"],
        "Boolean",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "symmetricDifference",
        "symmetricDifference<U>(other: ReadonlySetLike<U>): Set<T | U>",
        &["other: ReadonlySetLike<U>"],
        "Set<T | U>",
    ),
    StdMember::method(
        "union",
        "union<U>(other: ReadonlySetLike<U>): Set<T | U>",
        &["other: ReadonlySetLike<U>"],
        "Set<T | U>",
    ),
    StdMember::method(
        "values",
        "values(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
];

const SET_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Set",
    type_parameters: &["T"],
    index_read: None,
    bases: &["ReadonlySet"],
    members: SET_MEMBERS,
};

const STRING_MEMBERS: &[StdMember] = &[
    StdMember::property("length", "readonly length: Int", "Int", true),
    StdMember::method(
        "iterator",
        "iterator(): Iterator<String>",
        &[],
        "Iterator<String>",
    ),
    StdMember::method(
        "at",
        "at(index?: Int): Optional<String>",
        &["index?: Int"],
        "Optional<String>",
    ),
    StdMember::method(
        "charAt",
        "charAt(index?: Int): String",
        &["index?: Int"],
        "String",
    ),
    StdMember::method(
        "charCodeAt",
        "charCodeAt(index?: Int): Optional<Int>",
        &["index?: Int"],
        "Optional<Int>",
    ),
    StdMember::method(
        "codePointAt",
        "codePointAt(index?: Int): Optional<Int>",
        &["index?: Int"],
        "Optional<Int>",
    ),
    StdMember::method(
        "concat",
        "concat(...strings: String[]): String",
        &["...strings: String[]"],
        "String",
    ),
    StdMember::method(
        "endsWith",
        "endsWith(searchString: String, endPosition?: Int): Boolean",
        &["searchString: String", "endPosition?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "includes",
        "includes(searchString: String, position?: Int): Boolean",
        &["searchString: String", "position?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "indexOf",
        "indexOf(searchString: String, position?: Int): Int",
        &["searchString: String", "position?: Int"],
        "Int",
    ),
    StdMember::method("isWellFormed", "isWellFormed(): Boolean", &[], "Boolean"),
    StdMember::method(
        "lastIndexOf",
        "lastIndexOf(searchString: String, position?: Int): Int",
        &["searchString: String", "position?: Int"],
        "Int",
    ),
    StdMember::method(
        "match",
        "match(pattern: RegExp): Optional<Array<String> | RegExp.Match>",
        &["pattern: RegExp"],
        "Optional<Array<String> | RegExp.Match>",
    ),
    StdMember::method(
        "matchAll",
        "matchAll(pattern: RegExp): Iterator<RegExp.Match>",
        &["pattern: RegExp"],
        "Iterator<RegExp.Match>",
    ),
    StdMember::method(
        "normalize",
        "normalize(form?: \"NFC\" | \"NFD\" | \"NFKC\" | \"NFKD\"): String",
        &["form?: \"NFC\" | \"NFD\" | \"NFKC\" | \"NFKD\""],
        "String",
    ),
    StdMember::method(
        "padEnd",
        "padEnd(targetLength: Int, padString?: String): String",
        &["targetLength: Int", "padString?: String"],
        "String",
    ),
    StdMember::method(
        "padStart",
        "padStart(targetLength: Int, padString?: String): String",
        &["targetLength: Int", "padString?: String"],
        "String",
    ),
    StdMember::method(
        "repeat",
        "repeat(count: Int): String",
        &["count: Int"],
        "String",
    ),
    StdMember::method(
        "replace",
        "replace(searchValue: String | RegExp, replacement: String): String",
        &["searchValue: String | RegExp", "replacement: String"],
        "String",
    ),
    StdMember::method(
        "replaceAll",
        "replaceAll(searchValue: String | RegExp, replacement: String): String",
        &["searchValue: String | RegExp", "replacement: String"],
        "String",
    ),
    StdMember::method(
        "search",
        "search(pattern: RegExp): Int",
        &["pattern: RegExp"],
        "Int",
    ),
    StdMember::method(
        "slice",
        "slice(start?: Int, end?: Int): String",
        &["start?: Int", "end?: Int"],
        "String",
    ),
    StdMember::method(
        "split",
        "split(separator?: String, limit?: Int): Array<String>",
        &["separator?: String", "limit?: Int"],
        "Array<String>",
    ),
    StdMember::method(
        "startsWith",
        "startsWith(searchString: String, position?: Int): Boolean",
        &["searchString: String", "position?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "substring",
        "substring(start?: Int, end?: Int): String",
        &["start?: Int", "end?: Int"],
        "String",
    ),
    StdMember::method("toLowerCase", "toLowerCase(): String", &[], "String"),
    StdMember::method("toUpperCase", "toUpperCase(): String", &[], "String"),
    StdMember::method("toWellFormed", "toWellFormed(): String", &[], "String"),
    StdMember::method("toString", "toString(): String", &[], "String"),
    StdMember::method("trim", "trim(): String", &[], "String"),
    StdMember::method("trimEnd", "trimEnd(): String", &[], "String"),
    StdMember::method("trimStart", "trimStart(): String", &[], "String"),
    StdMember::method(
        "add",
        "add(operand: String): String",
        &["operand: String"],
        "String",
    ),
    StdMember::method(
        "equals",
        "equals(operand: String): Boolean",
        &["operand: String"],
        "Boolean",
    ),
    StdMember::method(
        "compareTo",
        "compareTo(operand: String): Ordering",
        &["operand: String"],
        "Ordering",
    ),
    StdMember::method("hashCode", "hashCode(): Int", &[], "Int"),
    StdMember::method("get", "get(index: Int): String", &["index: Int"], "String"),
    StdMember::static_method(
        "fromCharCode",
        "fromCharCode(...codeUnits: Int[]): String",
        &["...codeUnits: Int[]"],
        "String",
    ),
    StdMember::static_method(
        "fromCodePoint",
        "fromCodePoint(...codePoints: Int[]): String",
        &["...codePoints: Int[]"],
        "String",
    ),
    StdMember::static_method(
        "raw",
        "raw(template: String.RawTemplate, ...substitutions: unknown[]): String",
        &[
            "template: String.RawTemplate",
            "...substitutions: unknown[]",
        ],
        "String",
    ),
];

const STRING_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "String",
    type_parameters: &[],
    index_read: Some("String"),
    bases: &[
        "Addition",
        "Equatable",
        "Comparable",
        "Hashable",
        "IndexReadable",
        "Iterable",
    ],
    members: STRING_MEMBERS,
};

const OBJECT_MEMBERS: &[StdMember] = &[];

const OBJECT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Object",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: OBJECT_MEMBERS,
};

const ERROR_MEMBERS: &[StdMember] = &[
    StdMember::property("name", "name: String", "String", false),
    StdMember::property("message", "message: String", "String", false),
    StdMember::property("cause", "cause?: Optional<Error>", "Optional<Error>", false),
    StdMember::property(
        "stack",
        "stack?: Optional<String>",
        "Optional<String>",
        false,
    ),
    StdMember::constructor(
        "constructor(message?: String, cause?: Error)",
        &["message?: String", "cause?: Error"],
    ),
    StdMember::method("toString", "toString(): String", &[], "String"),
];

const ERROR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Error",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: ERROR_MEMBERS,
};

const INDEXED_ARRAY_SOURCE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "IndexedArraySource",
    type_parameters: &["T"],
    index_read: Some("T"),
    bases: &["IndexReadable"],
    members: &[StdMember::property(
        "length",
        "readonly length: Int",
        "Int",
        true,
    )],
};

const READONLYARRAY_MEMBERS: &[StdMember] = &[
    StdMember::method("get", "get(index: Int): T", &["index: Int"], "T"),
    StdMember::method(
        "at",
        "at(index: Int): Optional<T>",
        &["index: Int"],
        "Optional<T>",
    ),
    StdMember::method(
        "concat",
        "concat<U = never>(...items: U[]): Array<T | FlattenArrayElement<U>>",
        &["...items: U[]"],
        "Array<T | FlattenArrayElement<U>>",
    ),
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[Int, T]>",
        &[],
        "IteratorObject<[Int, T]>",
    ),
    StdMember::method(
        "every",
        "every(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Boolean",
        &["callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "filter",
        "filter(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Array<T>",
        &["callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>"],
        "Array<T>",
    ),
    StdMember::method(
        "find",
        "find(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Optional<T>",
        &["predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findIndex",
        "findIndex(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Int",
        &["predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>"],
        "Int",
    ),
    StdMember::method(
        "findLast",
        "findLast(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Optional<T>",
        &["predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findLastIndex",
        "findLastIndex(predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>): Int",
        &["predicate: ArrayCallback<Optional<T>, Boolean, ReadonlyArray<T>>"],
        "Int",
    ),
    StdMember::method(
        "flat",
        "flat(): Array<FlattenArrayElement<T>>",
        &[],
        "Array<FlattenArrayElement<T>>",
    ),
    StdMember::method(
        "flatMap",
        "flatMap<U>(mapper: ArrayCallback<T, U, ReadonlyArray<T>>): Array<FlattenArrayElement<U>>",
        &["mapper: ArrayCallback<T, U, ReadonlyArray<T>>"],
        "Array<FlattenArrayElement<U>>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: ArrayCallback<T, void, ReadonlyArray<T>>): void",
        &["callback: ArrayCallback<T, void, ReadonlyArray<T>>"],
        "void",
    ),
    StdMember::method(
        "includes",
        "includes(searchElement: unknown, fromIndex?: Int): Boolean",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "indexOf",
        "indexOf(searchElement: unknown, fromIndex?: Int): Int",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "join",
        "join(separator?: String): String",
        &["separator?: String"],
        "String",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<Int>",
        &[],
        "IteratorObject<Int>",
    ),
    StdMember::method(
        "lastIndexOf",
        "lastIndexOf(searchElement: unknown, fromIndex?: Int): Int",
        &["searchElement: unknown", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "map",
        "map<U>(callback: ArrayCallback<T, U, ReadonlyArray<T>>): Array<U>",
        &["callback: ArrayCallback<T, U, ReadonlyArray<T>>"],
        "Array<U>",
    ),
    StdMember::method(
        "reduce",
        "reduce(callback: ArrayReducer<T, T, ReadonlyArray<T>>): T",
        &["callback: ArrayReducer<T, T, ReadonlyArray<T>>"],
        "T",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight(callback: ArrayReducer<T, T, ReadonlyArray<T>>): T",
        &["callback: ArrayReducer<T, T, ReadonlyArray<T>>"],
        "T",
    ),
    StdMember::method(
        "slice",
        "slice(start?: Int, end?: Int): Array<T>",
        &["start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "some",
        "some(callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>): Boolean",
        &["callback: ArrayCallback<T, Boolean, ReadonlyArray<T>>"],
        "Boolean",
    ),
    StdMember::method("toReversed", "toReversed(): Array<T>", &[], "Array<T>"),
    StdMember::method(
        "toSorted",
        "toSorted(comparator?: ArrayComparator<T>): Array<T>",
        &["comparator?: ArrayComparator<T>"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method("toString", "toString(): String", &[], "String"),
    StdMember::method(
        "values",
        "values(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "with",
        "with<U>(index: Int, value: U): Array<T | U>",
        &["index: Int", "value: U"],
        "Array<T | U>",
    ),
    StdMember::method("iterator", "iterator(): Iterator<T>", &[], "Iterator<T>"),
];

const READONLY_ARRAY_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "ReadonlyArray",
    type_parameters: &["T"],
    index_read: Some("T"),
    bases: &["IndexedArraySource", "Iterable"],
    members: READONLYARRAY_MEMBERS,
};

const READONLYMAP_MEMBERS: &[StdMember] = &[
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[K, V]>",
        &[],
        "IteratorObject<[K, V]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: MapCallback<K, V, ReadonlyMap<K, V>>): void",
        &["callback: MapCallback<K, V, ReadonlyMap<K, V>>"],
        "void",
    ),
    StdMember::method(
        "get",
        "get(key: K): Optional<V>",
        &["key: K"],
        "Optional<V>",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<K>",
        &[],
        "IteratorObject<K>",
    ),
    StdMember::method(
        "values",
        "values(): IteratorObject<V>",
        &[],
        "IteratorObject<V>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): IteratorObject<[K, V]>",
        &[],
        "IteratorObject<[K, V]>",
    ),
];

const READONLY_MAP_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "ReadonlyMap",
    type_parameters: &["K", "V"],
    index_read: Some("Optional<V>"),
    bases: &["IndexReadable", "ReadonlySetLike", "Iterable"],
    members: READONLYMAP_MEMBERS,
};

const READONLYSET_MEMBERS: &[StdMember] = &[
    StdMember::method(
        "difference",
        "difference(other: ReadonlySetLike<T>): Set<T>",
        &["other: ReadonlySetLike<T>"],
        "Set<T>",
    ),
    StdMember::method(
        "entries",
        "entries(): IteratorObject<[T, T]>",
        &[],
        "IteratorObject<[T, T]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: SetCallback<T, ReadonlySet<T>>): void",
        &["callback: SetCallback<T, ReadonlySet<T>>"],
        "void",
    ),
    StdMember::method(
        "intersection",
        "intersection(other: ReadonlySetLike<T>): Set<T>",
        &["other: ReadonlySetLike<T>"],
        "Set<T>",
    ),
    StdMember::method(
        "isDisjointFrom",
        "isDisjointFrom(other: ReadonlySetLike<T>): Boolean",
        &["other: ReadonlySetLike<T>"],
        "Boolean",
    ),
    StdMember::method(
        "isSubsetOf",
        "isSubsetOf(other: ReadonlySetLike<T>): Boolean",
        &["other: ReadonlySetLike<T>"],
        "Boolean",
    ),
    StdMember::method(
        "isSupersetOf",
        "isSupersetOf<U>(other: ReadonlySetLike<U>): Boolean",
        &["other: ReadonlySetLike<U>"],
        "Boolean",
    ),
    StdMember::method(
        "keys",
        "keys(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "symmetricDifference",
        "symmetricDifference<U>(other: ReadonlySetLike<U>): Set<T | U>",
        &["other: ReadonlySetLike<U>"],
        "Set<T | U>",
    ),
    StdMember::method(
        "union",
        "union<U>(other: ReadonlySetLike<U>): Set<T | U>",
        &["other: ReadonlySetLike<U>"],
        "Set<T | U>",
    ),
    StdMember::method(
        "values",
        "values(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): IteratorObject<T>",
        &[],
        "IteratorObject<T>",
    ),
];

const READONLY_SET_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "ReadonlySet",
    type_parameters: &["T"],
    index_read: None,
    bases: &["ReadonlySetLike", "Iterable"],
    members: READONLYSET_MEMBERS,
};

const READONLYSETLIKE_MEMBERS: &[StdMember] = &[
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method("has", "has(value: T): Boolean", &["value: T"], "Boolean"),
    StdMember::method("keys", "keys(): Iterator<T>", &[], "Iterator<T>"),
];

const READONLY_SET_LIKE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "ReadonlySetLike",
    type_parameters: &["T"],
    index_read: None,
    bases: &[],
    members: READONLYSETLIKE_MEMBERS,
};

const INT_MEMBERS: &[StdMember] = &[
    StdMember::static_method("getMinValue", "getMinValue(): Int", &[], "Int"),
    StdMember::static_method("getMaxValue", "getMaxValue(): Int", &[], "Int"),
    StdMember::static_method(
        "parse",
        "parse(text: String, radix?: Int): Promise<Int, Error>",
        &["text: String", "radix?: Int"],
        "Promise<Int, Error>",
    ),
    StdMember::method(
        "toString",
        "toString(radix?: Int): String",
        &["radix?: Int"],
        "String",
    ),
    StdMember::method("toFloat", "toFloat(): Float", &[], "Float"),
    StdMember::method("toInt8", "toInt8(): Int.Int8", &[], "Int.Int8"),
    StdMember::method("toInt16", "toInt16(): Int.Int16", &[], "Int.Int16"),
    StdMember::method("toInt32", "toInt32(): Int.Int32", &[], "Int.Int32"),
    StdMember::method("toUInt8", "toUInt8(): Int.UInt8", &[], "Int.UInt8"),
    StdMember::method("toUInt16", "toUInt16(): Int.UInt16", &[], "Int.UInt16"),
    StdMember::method("toUInt32", "toUInt32(): Int.UInt32", &[], "Int.UInt32"),
    StdMember::method("toUInt64", "toUInt64(): Int.UInt64", &[], "Int.UInt64"),
    StdMember::method("add", "add(operand: Int): Int", &["operand: Int"], "Int"),
    StdMember::method(
        "subtract",
        "subtract(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "multiply",
        "multiply(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "divide",
        "divide(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "remainder",
        "remainder(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "exponentiate",
        "exponentiate(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "bitwiseAnd",
        "bitwiseAnd(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "bitwiseOr",
        "bitwiseOr(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "bitwiseXor",
        "bitwiseXor(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "leftShift",
        "leftShift(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "rightShift",
        "rightShift(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method(
        "unsignedRightShift",
        "unsignedRightShift(operand: Int): Int",
        &["operand: Int"],
        "Int",
    ),
    StdMember::method("positive", "positive(): Int", &[], "Int"),
    StdMember::method("negate", "negate(): Int", &[], "Int"),
    StdMember::method("bitwiseNot", "bitwiseNot(): Int", &[], "Int"),
    StdMember::method(
        "equals",
        "equals(operand: Int): Boolean",
        &["operand: Int"],
        "Boolean",
    ),
    StdMember::method(
        "compareTo",
        "compareTo(operand: Int): Ordering",
        &["operand: Int"],
        "Ordering",
    ),
    StdMember::method("hashCode", "hashCode(): Int", &[], "Int"),
];

const INT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Int",
    type_parameters: &[],
    index_read: None,
    bases: &[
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
        "BitwiseNot",
        "Equatable",
        "Comparable",
        "Hashable",
    ],
    members: INT_MEMBERS,
};

const FLOAT_MEMBERS: &[StdMember] = &[
    StdMember::static_method("getEpsilon", "getEpsilon(): Float", &[], "Float"),
    StdMember::static_method("getMinValue", "getMinValue(): Float", &[], "Float"),
    StdMember::static_method("getMaxValue", "getMaxValue(): Float", &[], "Float"),
    StdMember::static_method("getNaN", "getNaN(): Float", &[], "Float"),
    StdMember::static_method(
        "getPositiveInfinity",
        "getPositiveInfinity(): Float",
        &[],
        "Float",
    ),
    StdMember::static_method(
        "getNegativeInfinity",
        "getNegativeInfinity(): Float",
        &[],
        "Float",
    ),
    StdMember::static_method(
        "parse",
        "parse(text: String): Promise<Float, Error>",
        &["text: String"],
        "Promise<Float, Error>",
    ),
    StdMember::method("isFinite", "isFinite(): Boolean", &[], "Boolean"),
    StdMember::method("isNaN", "isNaN(): Boolean", &[], "Boolean"),
    StdMember::method("isInteger", "isInteger(): Boolean", &[], "Boolean"),
    StdMember::method(
        "toExponential",
        "toExponential(fractionDigits?: Int): String",
        &["fractionDigits?: Int"],
        "String",
    ),
    StdMember::method(
        "toFixed",
        "toFixed(fractionDigits?: Int): String",
        &["fractionDigits?: Int"],
        "String",
    ),
    StdMember::method(
        "toPrecision",
        "toPrecision(precision?: Int): String",
        &["precision?: Int"],
        "String",
    ),
    StdMember::method(
        "toString",
        "toString(radix?: Int): String",
        &["radix?: Int"],
        "String",
    ),
    StdMember::method("toInt", "toInt(): Int", &[], "Int"),
    StdMember::method(
        "add",
        "add(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method(
        "subtract",
        "subtract(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method(
        "multiply",
        "multiply(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method(
        "divide",
        "divide(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method(
        "remainder",
        "remainder(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method(
        "exponentiate",
        "exponentiate(operand: Float): Float",
        &["operand: Float"],
        "Float",
    ),
    StdMember::method("positive", "positive(): Float", &[], "Float"),
    StdMember::method("negate", "negate(): Float", &[], "Float"),
    StdMember::method(
        "equals",
        "equals(operand: Float): Boolean",
        &["operand: Float"],
        "Boolean",
    ),
    StdMember::method(
        "compareTo",
        "compareTo(operand: Float): Ordering",
        &["operand: Float"],
        "Ordering",
    ),
    StdMember::method("hashCode", "hashCode(): Int", &[], "Int"),
];

const FLOAT_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Float",
    type_parameters: &[],
    index_read: None,
    bases: &[
        "Addition",
        "Subtraction",
        "Multiplication",
        "Division",
        "Remainder",
        "Exponentiation",
        "Positive",
        "Negation",
        "Equatable",
        "Comparable",
        "Hashable",
    ],
    members: FLOAT_MEMBERS,
};

const BOOLEAN_MEMBERS: &[StdMember] = &[
    StdMember::method("toString", "toString(): String", &[], "String"),
    StdMember::method("not", "not(): Boolean", &[], "Boolean"),
    StdMember::method(
        "equals",
        "equals(operand: Boolean): Boolean",
        &["operand: Boolean"],
        "Boolean",
    ),
    StdMember::method("hashCode", "hashCode(): Int", &[], "Int"),
];

const BOOLEAN_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std",
    name: "Boolean",
    type_parameters: &[],
    index_read: None,
    bases: &["LogicalNot", "Equatable", "Hashable"],
    members: BOOLEAN_MEMBERS,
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
    StdMember::constructor(
        "constructor(executor: PromiseExecutor<T, E>)",
        &["executor: PromiseExecutor<T, E>"],
    ),
    StdMember::static_method(
        "resolve",
        "resolve(): Promise<void>",
        &[],
        "Promise<void>",
    ),
    StdMember::static_method(
        "reject",
        "reject<T = never, E extends Error = never>(reason: E): Promise<T, E>",
        &["reason: E"],
        "Promise<T, E>",
    ),
    StdMember::static_method(
        "all",
        "all<T, R = void>(values: Iterable<T, R>): Promise<Array<Awaited<T>>, Error & AwaitedError<T>>",
        &["values: Iterable<T, R>"],
        "Promise<Array<Awaited<T>>, Error & AwaitedError<T>>",
    ),
    StdMember::static_method(
        "allSettled",
        "allSettled<T, R = void>(values: Iterable<T, R>): Promise<Array<PromiseSettledResult<Awaited<T>, Error & AwaitedError<T>>>, never>",
        &["values: Iterable<T, R>"],
        "Promise<Array<PromiseSettledResult<Awaited<T>, Error & AwaitedError<T>>>, never>",
    ),
    StdMember::static_method(
        "any",
        "any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error>",
        &["values: Iterable<T, R>"],
        "Promise<Awaited<T>, Error>",
    ),
    StdMember::static_method(
        "race",
        "race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error & AwaitedError<T>>",
        &["values: Iterable<T, R>"],
        "Promise<Awaited<T>, Error & AwaitedError<T>>",
    ),
    StdMember::static_method(
        "try",
        "try<T, Args = []>(callback: PromiseCallback<T, Args>, ...args: Args): Promise<Awaited<T>, Error & AwaitedError<T>>",
        &["callback: PromiseCallback<T, Args>", "...args: Args"],
        "Promise<Awaited<T>, Error & AwaitedError<T>>",
    ),
    StdMember::static_method(
        "withResolvers",
        "withResolvers<T = unknown, E extends Error = never>(): PromiseWithResolvers<T, E>",
        &[],
        "PromiseWithResolvers<T, E>",
    ),
    StdMember::method(
        "then",
        "then<U, V>(onFulfilled: PromiseHandler<T, U>, onRejected: PromiseHandler<E, V>): Promise<Awaited<U | V>, Error & AwaitedError<U | V>>",
        &["onFulfilled: PromiseHandler<T, U>", "onRejected: PromiseHandler<E, V>"],
        "Promise<Awaited<U | V>, Error & AwaitedError<U | V>>",
    ),
    StdMember::method(
        "catch",
        "catch(onRejected?: Nullable<never>): Promise<T, E>",
        &["onRejected?: Nullable<never>"],
        "Promise<T, E>",
    ),
    StdMember::method(
        "finally",
        "finally<U = never>(onFinally?: Nullable<PromiseFinallyHandler<U>>): Promise<T, E | AwaitedError<U>>",
        &["onFinally?: Nullable<PromiseFinallyHandler<U>>"],
        "Promise<T, E | AwaitedError<U>>",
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
    members: &[
        StdMember::method("next", "next(): Output", &[], "Output"),
        StdMember::method(
            "iterator",
            "iterator(): Generator<T, R, Output>",
            &[],
            "Generator<T, R, Output>",
        ),
        StdMember::method("dispose", "dispose(): void", &[], "void"),
    ],
};

const CONSTRUCTOR_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/types",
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
    specifier: "std/types",
    name: "Disposable",
    type_parameters: &["R extends Awaitable<void, Error> = Awaitable<void, Error>"],
    index_read: None,
    bases: &[],
    members: &[StdMember::method("dispose", "dispose(): R", &[], "R")],
};

const HASHABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/types",
    name: "Hashable",
    type_parameters: &[],
    index_read: None,
    bases: &["Equatable"],
    members: &[StdMember::method("hashCode", "hashCode(): Int", &[], "Int")],
};

const CLONEABLE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/types",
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
    type_parameters: &["Operand = Int", "Output = this"],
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
    type_parameters: &["Operand = Int", "Output = this"],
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
    type_parameters: &["Operand = Int", "Output = this"],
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
    INT_CONTRACT,
    FLOAT_CONTRACT,
    BOOLEAN_CONTRACT,
    OBJECT_CONTRACT,
    ERROR_CONTRACT,
    INDEXED_ARRAY_SOURCE_CONTRACT,
    READONLY_ARRAY_CONTRACT,
    READONLY_MAP_CONTRACT,
    READONLY_SET_CONTRACT,
    READONLY_SET_LIKE_CONTRACT,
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
    StdExport::type_and_value("Int"),
    StdExport::type_and_value("Float"),
    StdExport::type_and_value("String"),
    StdExport::type_and_value("Boolean"),
    StdExport::type_and_value("Object"),
    StdExport::class("Error"),
    StdExport::type_and_value("RegExp"),
    StdExport::enumeration("AnnotationTarget", 0, 0, ANNOTATION_TARGET_MEMBERS),
    StdExport::enumeration("AnnotationRetention", 0, 0, RETENTION_POLICY_MEMBERS),
    StdExport::enumeration("EvaluationTarget", 0, 0, EVALUATION_TARGET_MEMBERS),
    StdExport::enumeration("PlatformTarget", 0, 0, PLATFORM_TARGET_MEMBERS),
    StdExport::enumeration("ArchitectureTarget", 0, 0, ARCHITECTURE_TARGET_MEMBERS),
    StdExport::meta_annotation("Target", "std:MetaAnnotation.Target"),
    StdExport::meta_annotation("Retention", "std:MetaAnnotation.Retention"),
    StdExport::meta_annotation("Repeatable", "std:MetaAnnotation.Repeatable"),
    StdExport::meta_annotation("Inherited", "std:MetaAnnotation.Inherited"),
    StdExport::builtin_macro("Evaluation", "std:BuiltinMacro.Evaluation"),
    StdExport::builtin_macro("Platform", "std:BuiltinMacro.Platform"),
    StdExport::builtin_macro("Architecture", "std:BuiltinMacro.Architecture"),
];

const TYPES_EXPORTS: &[StdExport] = &[
    StdExport::type_only_with_arity("Optional", 1, 1),
    StdExport::type_only_with_arity("Nullable", 1, 1),
    StdExport::type_only_with_arity("Nullish", 1, 1),
    StdExport::type_only_with_arity("NonNullable", 1, 1),
    StdExport::type_only_with_arity("Exclude", 2, 2),
    StdExport::type_only_with_arity("Extract", 2, 2),
    StdExport::type_only_with_arity("Callable", 2, 2),
    StdExport::type_only_with_arity("Parameters", 1, 1),
    StdExport::type_only_with_arity("ReturnType", 1, 1),
    StdExport::type_only_with_arity("Constructor", 1, 2),
    StdExport::type_only_with_arity("InstanceType", 1, 1),
    StdExport::type_only_with_arity("ConstructorParameters", 1, 1),
    StdExport::type_only_with_arity("Awaitable", 1, 2),
    StdExport::type_only_with_arity("Awaited", 1, 1),
    StdExport::type_only_with_arity("AwaitedError", 1, 1),
    StdExport::type_only_with_arity("Disposable", 0, 1),
    StdExport::type_only_with_arity("Cloneable", 0, 1),
    StdExport::type_only("Hashable"),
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
        "PromiseSettledResult",
        1,
        2,
        PROMISE_SETTLED_RESULT_MEMBERS,
        &["T", "E extends Error = never"],
    ),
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
    StdExport::type_only("Base64Alphabet"),
    StdExport::type_only("Base64LastChunkHandling"),
    StdExport::class("Uint8ArrayFromBase64Options"),
    StdExport::class("Uint8ArrayToBase64Options"),
    StdExport::type_only("Uint8ArrayDecodeResult"),
    StdExport::type_only("AtomicNumberArray"),
    StdExport::value("Atomics"),
    StdExport::type_only("AllowSharedBufferSource"),
    StdExport::type_only("TextEncoderEncodeIntoResult"),
    StdExport::class("TextEncoder"),
    StdExport::class("TextDecoderOptions"),
    StdExport::class("TextDecoder"),
    StdExport::value("Base64"),
];

const UTILS_EXPORTS: &[StdExport] = &[
    StdExport::namespace("Math"),
    StdExport::class("Date"),
    StdExport::namespace("JSON"),
];

const PROCESS_EXPORTS: &[StdExport] = &[StdExport::namespace("Console")];

pub fn is_ast_node_type_name(name: &str) -> bool {
    crate::ast::is_ast_node_type_name(name)
}

pub fn module_exports(specifier: &str) -> Option<&'static [StdExport]> {
    match specifier {
        "std" => Some(STD_EXPORTS),
        "std/types" => Some(TYPES_EXPORTS),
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
        TYPES_EXPORTS,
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
        TYPES_EXPORTS,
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
    type_contract(name)
        .map(|contract| contract.bases)
        .unwrap_or(&[])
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
