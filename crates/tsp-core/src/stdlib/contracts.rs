//! Standard library: 类型契约与枚举成员表.

use super::*;

pub(super) const SETTLE_MODE_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("FailFast", 0),
    StdEnumMember::number("AllSettled", 1),
];

pub(super) const ITERATOR_RESULT_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Yield", &[StdEnumField::new("value", "T")]),
    StdEnumMember::tagged("Done", &[StdEnumField::new("value", "R")]),
];

pub(super) const EVALUATION_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("CompileTime", 0),
    StdEnumMember::number("Runtime", 1),
];

pub(super) const PLATFORM_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Windows", 0),
    StdEnumMember::number("MacOS", 1),
    StdEnumMember::number("Linux", 2),
    StdEnumMember::number("Android", 3),
    StdEnumMember::number("IOS", 4),
    StdEnumMember::number("HarmonyOS", 5),
    StdEnumMember::number("OpenHarmony", 6),
    StdEnumMember::number("FreeBSD", 7),
];

pub(super) const ARCHITECTURE_TARGET_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("X64", 0),
    StdEnumMember::number("ARM64", 1),
    StdEnumMember::number("X86", 2),
    StdEnumMember::number("ARM", 3),
    StdEnumMember::number("RISCV64", 4),
    StdEnumMember::number("WASM32", 5),
    StdEnumMember::number("WASM64", 6),
];

pub(super) const ANNOTATION_TARGET_MEMBERS: &[StdEnumMember] = &[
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

pub(super) const RETENTION_POLICY_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::string("Source", "source"),
    StdEnumMember::string("Binary", "binary"),
    StdEnumMember::string("Runtime", "runtime"),
];

pub(super) const MONTH_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("January", 1),
    StdEnumMember::number("February", 2),
    StdEnumMember::number("March", 3),
    StdEnumMember::number("April", 4),
    StdEnumMember::number("May", 5),
    StdEnumMember::number("June", 6),
    StdEnumMember::number("July", 7),
    StdEnumMember::number("August", 8),
    StdEnumMember::number("September", 9),
    StdEnumMember::number("October", 10),
    StdEnumMember::number("November", 11),
    StdEnumMember::number("December", 12),
];

pub(super) const WEEKDAY_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::number("Monday", 1),
    StdEnumMember::number("Tuesday", 2),
    StdEnumMember::number("Wednesday", 3),
    StdEnumMember::number("Thursday", 4),
    StdEnumMember::number("Friday", 5),
    StdEnumMember::number("Saturday", 6),
    StdEnumMember::number("Sunday", 7),
];

pub(super) const JSON_VALUE_MEMBERS: &[StdEnumMember] = &[
    StdEnumMember::tagged("Null", &[]),
    StdEnumMember::tagged("Boolean", &[StdEnumField::new("value", "Boolean")]),
    StdEnumMember::tagged("Number", &[StdEnumField::new("value", "Float")]),
    StdEnumMember::tagged("String", &[StdEnumField::new("value", "String")]),
    StdEnumMember::tagged("Array", &[StdEnumField::new("items", "Array<JsonValue>")]),
    StdEnumMember::tagged(
        "Object",
        &[StdEnumField::new("entries", "Map<String, JsonValue>")],
    ),
];

pub(super) const TEXT_ENCODING_MEMBERS: &[StdEnumMember] = &[StdEnumMember::number("Utf8", 0)];

const ARRAY_MEMBERS: &[StdMember] = &[
    StdMember::constructor("constructor()", &[]),
    StdMember::static_method(
        "from",
        "from<T, R = void>(items: Iterable<T, R> | Array.IndexedSource<T>, mapper?: undefined): Array<T>",
        &["items: Iterable<T, R> | Array.IndexedSource<T>", "mapper?: undefined"],
        "Array<T>",
    ),
    StdMember::property("length", "readonly length: Int", "Int", true),
    StdMember::method("get", "get(index: Int): T", &["index: Int"], "T"),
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
        "concat<U = never>(...items: U[]): Array<T | Array.FlattenElement<U>>",
        &["...items: U[]"],
        "Array<T | Array.FlattenElement<U>>",
    ),
    StdMember::method(
        "copyWithin",
        "copyWithin(target: Int, start?: Int, end?: Int): this",
        &["target: Int", "start?: Int", "end?: Int"],
        "this",
    ),
    StdMember::method(
        "entries",
        "entries(): Iterator.Object<[Int, T]>",
        &[],
        "Iterator.Object<[Int, T]>",
    ),
    StdMember::method(
        "every",
        "every(callback: Array.Predicate<T, Array<T>>): Boolean",
        &["callback: Array.Predicate<T, Array<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "fill",
        "fill(value: T, start?: Int, end?: Int): this",
        &["value: T", "start?: Int", "end?: Int"],
        "this",
    ),
    StdMember::method(
        "filter",
        "filter(callback: Array.Predicate<T, Array<T>>): Array<T>",
        &["callback: Array.Predicate<T, Array<T>>"],
        "Array<T>",
    ),
    StdMember::method(
        "findFirst",
        "findFirst(predicate: Array.Predicate<T, Array<T>>): Optional<T>",
        &["predicate: Array.Predicate<T, Array<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findFirstIndex",
        "findFirstIndex(predicate: Array.Predicate<T, Array<T>>): Int",
        &["predicate: Array.Predicate<T, Array<T>>"],
        "Int",
    ),
    StdMember::method(
        "findLast",
        "findLast(predicate: Array.Predicate<T, Array<T>>): Optional<T>",
        &["predicate: Array.Predicate<T, Array<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findLastIndex",
        "findLastIndex(predicate: Array.Predicate<T, Array<T>>): Int",
        &["predicate: Array.Predicate<T, Array<T>>"],
        "Int",
    ),
    StdMember::method(
        "flat",
        "flat(): Array<Array.FlattenAtAnyDepth<T>>",
        &[],
        "Array<Array.FlattenAtAnyDepth<T>>",
    ),
    StdMember::method(
        "flat",
        "flat(depth: Int): Array<Array.FlattenAtAnyDepth<T>>",
        &["depth: Int"],
        "Array<Array.FlattenAtAnyDepth<T>>",
    ),
    StdMember::method(
        "flatMap",
        "flatMap<U>(mapper: Array.Mapper<T, U, Array<T>>): Array<Array.FlattenElement<U>>",
        &["mapper: Array.Mapper<T, U, Array<T>>"],
        "Array<Array.FlattenElement<U>>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Array.ForEachCallback<T, Array<T>>): void",
        &["callback: Array.ForEachCallback<T, Array<T>>"],
        "void",
    ),
    StdMember::method(
        "includes",
        "includes(searchElement: T, fromIndex?: Int): Boolean",
        &["searchElement: T", "fromIndex?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "firstIndexOf",
        "firstIndexOf(searchElement: T, fromIndex?: Int): Int",
        &["searchElement: T", "fromIndex?: Int"],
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
        "keys(): Iterator.Object<Int>",
        &[],
        "Iterator.Object<Int>",
    ),
    StdMember::method(
        "lastIndexOf",
        "lastIndexOf(searchElement: T, fromIndex?: Int): Int",
        &["searchElement: T", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "map",
        "map<U>(mapper: Array.Mapper<T, U, Array<T>>): Array<U>",
        &["mapper: Array.Mapper<T, U, Array<T>>"],
        "Array<U>",
    ),
    StdMember::method("pop", "pop(): Optional<T>", &[], "Optional<T>"),
    StdMember::method("push", "push(...items: T[]): Int", &["...items: T[]"], "Int"),
    StdMember::method(
        "reduce",
        "reduce(callback: Array.Reducer<T, T, Array<T>>): T",
        &["callback: Array.Reducer<T, T, Array<T>>"],
        "T",
    ),
    StdMember::method(
        "reduce",
        "reduce<A>(callback: Array.Reducer<T, A, Array<T>>, initialValue: A): A",
        &["callback: Array.Reducer<T, A, Array<T>>", "initialValue: A"],
        "A",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight(callback: Array.Reducer<T, T, Array<T>>): T",
        &["callback: Array.Reducer<T, T, Array<T>>"],
        "T",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight<A>(callback: Array.Reducer<T, A, Array<T>>, initialValue: A): A",
        &["callback: Array.Reducer<T, A, Array<T>>", "initialValue: A"],
        "A",
    ),
    StdMember::method("reverse", "reverse(): this", &[], "this"),
    StdMember::method("shift", "shift(): Optional<T>", &[], "Optional<T>"),
    StdMember::method(
        "slice",
        "slice(start?: Int, end?: Int): Array<T>",
        &["start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "some",
        "some(callback: Array.Predicate<T, Array<T>>): Boolean",
        &["callback: Array.Predicate<T, Array<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "sort",
        "sort<Element extends Comparable<T> = T>(): this",
        &[],
        "this",
    ),
    StdMember::method(
        "sort",
        "sort(comparator: Array.Comparator<T>): this",
        &["comparator: Array.Comparator<T>"],
        "this",
    ),
    StdMember::method(
        "splice",
        "splice(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "splice",
        "splice(start: Optional<Int>, deleteCount: Optional<Int>, ...items: T[]): Array<T>",
        &[
            "start: Optional<Int>",
            "deleteCount: Optional<Int>",
            "...items: T[]",
        ],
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
        "toSorted<Element extends Comparable<T> = T>(): Array<T>",
        &[],
        "Array<T>",
    ),
    StdMember::method(
        "toSorted",
        "toSorted(comparator: Array.Comparator<T>): Array<T>",
        &["comparator: Array.Comparator<T>"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced<U = never>(start: Optional<Int>, skipCount: Optional<Int>, ...items: U[]): Array<T | U>",
        &[
            "start: Optional<Int>",
            "skipCount: Optional<Int>",
            "...items: U[]",
        ],
        "Array<T | U>",
    ),
    StdMember::method("toString", "toString(): String", &[], "String"),
    StdMember::method(
        "unshift",
        "unshift(...items: T[]): Int",
        &["...items: T[]"],
        "Int",
    ),
    StdMember::method(
        "values",
        "values(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
    ),
    StdMember::method(
        "with",
        "with<U>(index: Int, value: U): Array<T | U>",
        &["index: Int", "value: U"],
        "Array<T | U>",
    ),
    StdMember::method("iterator", "iterator(): Iterator<T>", &[], "Iterator<T>"),
    StdMember::method("clone", "clone(): this", &[], "this"),
];

const ARRAY_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Array",
    type_parameters: &["T"],
    index_read: Some("T"),
    bases: &[
        "ReadonlyArray",
        "IndexReadable",
        "IndexWritable",
        "Iterable",
        "Cloneable",
    ],
    members: ARRAY_MEMBERS,
};

const MAP_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Iterable<readonly [K, V], R>)",
        &["iterable?: Iterable<readonly [K, V], R>"],
    ),
    StdMember::static_method(
        "groupBy",
        "groupBy<T, Key, R = void>(items: Iterable<T, R>, callback: Map.Initializer<T, Key>): Map<Key, Array<T>>",
        &[
            "items: Iterable<T, R>",
            "callback: Map.Initializer<T, Key>",
        ],
        "Map<Key, Array<T>>",
    ),
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method("clear", "clear(): void", &[], "void"),
    StdMember::method(
        "delete",
        "delete(key: K): Boolean",
        &["key: K"],
        "Boolean",
    ),
    StdMember::method(
        "entries",
        "entries(): Iterator.Object<[K, V]>",
        &[],
        "Iterator.Object<[K, V]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Map.Callback<K, V, Map<K, V>>): void",
        &["callback: Map.Callback<K, V, Map<K, V>>"],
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
        "getOrInsertComputed(key: K, callback: Map.Initializer<K, V>): V",
        &["key: K", "callback: Map.Initializer<K, V>"],
        "V",
    ),
    StdMember::method("has", "has(key: K): Boolean", &["key: K"], "Boolean"),
    StdMember::method(
        "keys",
        "keys(): Iterator.Object<K>",
        &[],
        "Iterator.Object<K>",
    ),
    StdMember::method(
        "set",
        "set(key: K, value: V): this",
        &["key: K", "value: V"],
        "this",
    ),
    StdMember::method(
        "values",
        "values(): Iterator.Object<V>",
        &[],
        "Iterator.Object<V>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): Iterator<[K, V]>",
        &[],
        "Iterator<[K, V]>",
    ),
    StdMember::method("clone", "clone(): this", &[], "this"),
];

const MAP_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Map",
    type_parameters: &["K", "V"],
    index_read: None,
    bases: &["ReadonlyMap", "ReadonlySetLike", "Iterable", "Cloneable"],
    members: MAP_MEMBERS,
};

const SET_MEMBERS: &[StdMember] = &[
    StdMember::constructor(
        "constructor<R = void>(iterable?: Iterable<T, R>)",
        &["iterable?: Iterable<T, R>"],
    ),
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method("add", "add(value: T): this", &["value: T"], "this"),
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
        "entries(): Iterator.Object<[T, T]>",
        &[],
        "Iterator.Object<[T, T]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Set.Callback<T, Set<T>>): void",
        &["callback: Set.Callback<T, Set<T>>"],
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
        "keys(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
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
        "values(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
    ),
    StdMember::method("iterator", "iterator(): Iterator<T>", &[], "Iterator<T>"),
    StdMember::method("clone", "clone(): this", &[], "this"),
];

const SET_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "Set",
    type_parameters: &["T"],
    index_read: None,
    bases: &["ReadonlySet", "ReadonlySetLike", "Iterable", "Cloneable"],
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
    name: "Array.IndexedSource",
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
    StdMember::property("length", "readonly length: Int", "Int", true),
    StdMember::method("get", "get(index: Int): T", &["index: Int"], "T"),
    StdMember::method(
        "at",
        "at(index: Int): Optional<T>",
        &["index: Int"],
        "Optional<T>",
    ),
    StdMember::method(
        "concat",
        "concat<U = never>(...items: U[]): Array<T | Array.FlattenElement<U>>",
        &["...items: U[]"],
        "Array<T | Array.FlattenElement<U>>",
    ),
    StdMember::method(
        "entries",
        "entries(): Iterator.Object<[Int, T]>",
        &[],
        "Iterator.Object<[Int, T]>",
    ),
    StdMember::method(
        "every",
        "every(callback: Array.Predicate<T, ReadonlyArray<T>>): Boolean",
        &["callback: Array.Predicate<T, ReadonlyArray<T>>"],
        "Boolean",
    ),
    StdMember::method(
        "filter",
        "filter(callback: Array.Predicate<T, ReadonlyArray<T>>): Array<T>",
        &["callback: Array.Predicate<T, ReadonlyArray<T>>"],
        "Array<T>",
    ),
    StdMember::method(
        "findFirst",
        "findFirst(predicate: Array.Predicate<T, ReadonlyArray<T>>): Optional<T>",
        &["predicate: Array.Predicate<T, ReadonlyArray<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findFirstIndex",
        "findFirstIndex(predicate: Array.Predicate<T, ReadonlyArray<T>>): Int",
        &["predicate: Array.Predicate<T, ReadonlyArray<T>>"],
        "Int",
    ),
    StdMember::method(
        "findLast",
        "findLast(predicate: Array.Predicate<T, ReadonlyArray<T>>): Optional<T>",
        &["predicate: Array.Predicate<T, ReadonlyArray<T>>"],
        "Optional<T>",
    ),
    StdMember::method(
        "findLastIndex",
        "findLastIndex(predicate: Array.Predicate<T, ReadonlyArray<T>>): Int",
        &["predicate: Array.Predicate<T, ReadonlyArray<T>>"],
        "Int",
    ),
    StdMember::method(
        "flat",
        "flat(): Array<Array.FlattenAtAnyDepth<T>>",
        &[],
        "Array<Array.FlattenAtAnyDepth<T>>",
    ),
    StdMember::method(
        "flat",
        "flat(depth: Int): Array<Array.FlattenAtAnyDepth<T>>",
        &["depth: Int"],
        "Array<Array.FlattenAtAnyDepth<T>>",
    ),
    StdMember::method(
        "flatMap",
        "flatMap<U>(mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<Array.FlattenElement<U>>",
        &["mapper: Array.Mapper<T, U, ReadonlyArray<T>>"],
        "Array<Array.FlattenElement<U>>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Array.ForEachCallback<T, ReadonlyArray<T>>): void",
        &["callback: Array.ForEachCallback<T, ReadonlyArray<T>>"],
        "void",
    ),
    StdMember::method(
        "includes",
        "includes(searchElement: T, fromIndex?: Int): Boolean",
        &["searchElement: T", "fromIndex?: Int"],
        "Boolean",
    ),
    StdMember::method(
        "firstIndexOf",
        "firstIndexOf(searchElement: T, fromIndex?: Int): Int",
        &["searchElement: T", "fromIndex?: Int"],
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
        "keys(): Iterator.Object<Int>",
        &[],
        "Iterator.Object<Int>",
    ),
    StdMember::method(
        "lastIndexOf",
        "lastIndexOf(searchElement: T, fromIndex?: Int): Int",
        &["searchElement: T", "fromIndex?: Int"],
        "Int",
    ),
    StdMember::method(
        "map",
        "map<U>(mapper: Array.Mapper<T, U, ReadonlyArray<T>>): Array<U>",
        &["mapper: Array.Mapper<T, U, ReadonlyArray<T>>"],
        "Array<U>",
    ),
    StdMember::method(
        "reduce",
        "reduce(callback: Array.Reducer<T, T, ReadonlyArray<T>>): T",
        &["callback: Array.Reducer<T, T, ReadonlyArray<T>>"],
        "T",
    ),
    StdMember::method(
        "reduce",
        "reduce<A>(callback: Array.Reducer<T, A, ReadonlyArray<T>>, initialValue: A): A",
        &[
            "callback: Array.Reducer<T, A, ReadonlyArray<T>>",
            "initialValue: A",
        ],
        "A",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight(callback: Array.Reducer<T, T, ReadonlyArray<T>>): T",
        &["callback: Array.Reducer<T, T, ReadonlyArray<T>>"],
        "T",
    ),
    StdMember::method(
        "reduceRight",
        "reduceRight<A>(callback: Array.Reducer<T, A, ReadonlyArray<T>>, initialValue: A): A",
        &[
            "callback: Array.Reducer<T, A, ReadonlyArray<T>>",
            "initialValue: A",
        ],
        "A",
    ),
    StdMember::method(
        "slice",
        "slice(start?: Int, end?: Int): Array<T>",
        &["start?: Int", "end?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "some",
        "some(callback: Array.Predicate<T, ReadonlyArray<T>>): Boolean",
        &["callback: Array.Predicate<T, ReadonlyArray<T>>"],
        "Boolean",
    ),
    StdMember::method("toReversed", "toReversed(): Array<T>", &[], "Array<T>"),
    StdMember::method(
        "toSorted",
        "toSorted<Element extends Comparable<T> = T>(): Array<T>",
        &[],
        "Array<T>",
    ),
    StdMember::method(
        "toSorted",
        "toSorted(comparator: Array.Comparator<T>): Array<T>",
        &["comparator: Array.Comparator<T>"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced(start?: Int): Array<T>",
        &["start?: Int"],
        "Array<T>",
    ),
    StdMember::method(
        "toSpliced",
        "toSpliced<U = never>(start: Optional<Int>, skipCount: Optional<Int>, ...items: U[]): Array<T | U>",
        &[
            "start: Optional<Int>",
            "skipCount: Optional<Int>",
            "...items: U[]",
        ],
        "Array<T | U>",
    ),
    StdMember::method("toString", "toString(): String", &[], "String"),
    StdMember::method(
        "values",
        "values(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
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
    bases: &["Array.IndexedSource", "Iterable"],
    members: READONLYARRAY_MEMBERS,
};

const READONLYMAP_MEMBERS: &[StdMember] = &[
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method(
        "entries",
        "entries(): Iterator.Object<[K, V]>",
        &[],
        "Iterator.Object<[K, V]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Map.Callback<K, V, ReadonlyMap<K, V>>): void",
        &["callback: Map.Callback<K, V, ReadonlyMap<K, V>>"],
        "void",
    ),
    StdMember::method(
        "get",
        "get(key: K): Optional<V>",
        &["key: K"],
        "Optional<V>",
    ),
    StdMember::method("has", "has(key: K): Boolean", &["key: K"], "Boolean"),
    StdMember::method(
        "keys",
        "keys(): Iterator.Object<K>",
        &[],
        "Iterator.Object<K>",
    ),
    StdMember::method(
        "values",
        "values(): Iterator.Object<V>",
        &[],
        "Iterator.Object<V>",
    ),
    StdMember::method(
        "iterator",
        "iterator(): Iterator<[K, V]>",
        &[],
        "Iterator<[K, V]>",
    ),
];

const READONLY_MAP_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/collections",
    name: "ReadonlyMap",
    type_parameters: &["K", "V"],
    index_read: None,
    bases: &["ReadonlySetLike", "Iterable"],
    members: READONLYMAP_MEMBERS,
};

const READONLYSET_MEMBERS: &[StdMember] = &[
    StdMember::property("size", "readonly size: Int", "Int", true),
    StdMember::method(
        "difference",
        "difference(other: ReadonlySetLike<T>): Set<T>",
        &["other: ReadonlySetLike<T>"],
        "Set<T>",
    ),
    StdMember::method(
        "entries",
        "entries(): Iterator.Object<[T, T]>",
        &[],
        "Iterator.Object<[T, T]>",
    ),
    StdMember::method(
        "forEach",
        "forEach(callback: Set.Callback<T, ReadonlySet<T>>): void",
        &["callback: Set.Callback<T, ReadonlySet<T>>"],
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
        "keys(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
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
        "values(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
    ),
    StdMember::method("iterator", "iterator(): Iterator<T>", &[], "Iterator<T>"),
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
    StdMember::method(
        "keys",
        "keys(): Iterator.Object<T>",
        &[],
        "Iterator.Object<T>",
    ),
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
    StdMember::method(
        "onAbort",
        "onAbort(listener: AbortSignal.Listener): Disposable<void>",
        &["listener: AbortSignal.Listener"],
        "Disposable<void>",
    ),
    StdMember::method(
        "waitAborted",
        "waitAborted(): Promise<Optional<Error>, never>",
        &[],
        "Promise<Optional<Error>, never>",
    ),
    StdMember::static_method(
        "abort",
        "abort(reason?: Error): AbortSignal",
        &["reason?: Error"],
        "AbortSignal",
    ),
    StdMember::static_method(
        "timeout",
        "timeout(milliseconds: Int): AbortSignal",
        &["milliseconds: Int"],
        "AbortSignal",
    ),
    StdMember::static_method(
        "any",
        "any(signals: Iterable<AbortSignal>): AbortSignal",
        &["signals: Iterable<AbortSignal>"],
        "AbortSignal",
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
        "constructor(executor: Promise.Executor<T, E>)",
        &["executor: Promise.Executor<T, E>"],
    ),
    StdMember::static_method(
        "resolve",
        "resolve(): Promise<void>",
        &[],
        "Promise<void>",
    ),
    StdMember::static_method(
        "resolve",
        "resolve<T>(value: T): Promise<Awaited<T>, AwaitedError<T>>",
        &["value: T"],
        "Promise<Awaited<T>, AwaitedError<T>>",
    ),
    StdMember::static_method(
        "reject",
        "reject<T = never, E extends Error = never>(reason: E): Promise<T, E>",
        &["reason: E"],
        "Promise<T, E>",
    ),
    StdMember::static_method(
        "all",
        "all<T, R = void>(values: Iterable<T, R>, mode?: SettleMode.FailFast): Promise<Array<Awaited<T>>, AwaitedError<T>>",
        &["values: Iterable<T, R>", "mode?: SettleMode.FailFast"],
        "Promise<Array<Awaited<T>>, AwaitedError<T>>",
    ),
    StdMember::static_method(
        "all",
        "all<T, R = void>(values: Iterable<T, R>, mode: SettleMode.AllSettled): Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>",
        &["values: Iterable<T, R>", "mode: SettleMode.AllSettled"],
        "Promise<Array<Promise.SettledResult<Awaited<T>, AwaitedError<T>>>, never>",
    ),
    StdMember::static_method(
        "any",
        "any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error>",
        &["values: Iterable<T, R>"],
        "Promise<Awaited<T>, Error>",
    ),
    StdMember::static_method(
        "race",
        "race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, AwaitedError<T>>",
        &["values: Iterable<T, R>"],
        "Promise<Awaited<T>, AwaitedError<T>>",
    ),
    StdMember::static_method(
        "withResolvers",
        "withResolvers<T = unknown, E extends Error = never>(): Promise.WithResolvers<T, E>",
        &[],
        "Promise.WithResolvers<T, E>",
    ),
    StdMember::method(
        "then",
        "then<U, V>(onFulfilled: Promise.Handler<T, U>, onRejected: Promise.Handler<E, V>): Promise<Awaited<U | V>, AwaitedError<U | V>>",
        &[
            "onFulfilled: Promise.Handler<T, U>",
            "onRejected: Promise.Handler<E, V>",
        ],
        "Promise<Awaited<U | V>, AwaitedError<U | V>>",
    ),
    StdMember::method(
        "then",
        "then<U, V = never>(onFulfilled: Promise.Handler<T, U>, onRejected?: Promise.Handler<E, V>): Promise<Awaited<U | V>, E | AwaitedError<U | V>>",
        &[
            "onFulfilled: Promise.Handler<T, U>",
            "onRejected?: Promise.Handler<E, V>",
        ],
        "Promise<Awaited<U | V>, E | AwaitedError<U | V>>",
    ),
    StdMember::method(
        "then",
        "then<U = never, V = never>(onFulfilled?: Promise.Handler<T, U>, onRejected?: Promise.Handler<E, V>): Promise<T | Awaited<U | V>, E | AwaitedError<U | V>>",
        &[
            "onFulfilled?: Promise.Handler<T, U>",
            "onRejected?: Promise.Handler<E, V>",
        ],
        "Promise<T | Awaited<U | V>, E | AwaitedError<U | V>>",
    ),
    StdMember::method(
        "catch",
        "catch<U>(onRejected: Promise.Handler<E, U>): Promise<T | Awaited<U>, AwaitedError<U>>",
        &["onRejected: Promise.Handler<E, U>"],
        "Promise<T | Awaited<U>, AwaitedError<U>>",
    ),
    StdMember::method(
        "finally",
        "finally<U = never>(onFinally?: Promise.FinallyHandler<U>): Promise<T, E | AwaitedError<U>>",
        &["onFinally?: Promise.FinallyHandler<U>"],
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

const TIMER_MEMBERS: &[StdMember] = &[
    StdMember::property("active", "readonly active: Boolean", "Boolean", true),
    StdMember::method("dispose", "dispose(): void", &[], "void"),
    StdMember::method(
        "reset",
        "reset(milliseconds?: Int): void",
        &["milliseconds?: Int"],
        "void",
    ),
    StdMember::static_method(
        "sleep",
        "sleep(milliseconds: Int): Promise<void, never>",
        &["milliseconds: Int"],
        "Promise<void, never>",
    ),
    StdMember::static_method(
        "sleep",
        "sleep(milliseconds: Int, signal: AbortSignal): Promise<void, Error>",
        &["milliseconds: Int", "signal: AbortSignal"],
        "Promise<void, Error>",
    ),
    StdMember::static_method(
        "timeout",
        "timeout(milliseconds: Int, callback: Timer.Callback): Timer",
        &["milliseconds: Int", "callback: Timer.Callback"],
        "Timer",
    ),
    StdMember::static_method(
        "timeout",
        "timeout<T, E extends Error>(milliseconds: Int, task: Promise<T, E>): Promise<T, E | Error>",
        &["milliseconds: Int", "task: Promise<T, E>"],
        "Promise<T, E | Error>",
    ),
    StdMember::static_method(
        "interval",
        "interval(milliseconds: Int): Iterable<Int, void, Promise<IteratorResult<Int, void>, never>>",
        &["milliseconds: Int"],
        "Iterable<Int, void, Promise<IteratorResult<Int, void>, never>>",
    ),
    StdMember::static_method(
        "interval",
        "interval(milliseconds: Int, signal: AbortSignal): Iterable<Int, void, Promise<IteratorResult<Int, void>, Error>>",
        &["milliseconds: Int", "signal: AbortSignal"],
        "Iterable<Int, void, Promise<IteratorResult<Int, void>, Error>>",
    ),
];

const TIMER_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/async",
    name: "Timer",
    type_parameters: &[],
    index_read: None,
    bases: &["Disposable"],
    members: TIMER_MEMBERS,
};

const DATE_MEMBERS: &[StdMember] = &[
    StdMember::static_method("now", "now(): Date", &[], "Date"),
    StdMember::static_method("utc", "utc(): Date", &[], "Date"),
    StdMember::static_method("timestamp", "timestamp(): Int", &[], "Int"),
    StdMember::static_method(
        "fromTimestamp",
        "fromTimestamp(milliseconds: Int): Date",
        &["milliseconds: Int"],
        "Date",
    ),
    StdMember::static_method(
        "parse",
        "parse(text: String): Promise<Date, Error>",
        &["text: String"],
        "Promise<Date, Error>",
    ),
    StdMember::static_method(
        "create",
        "create(year: Int, month: Month, day: Int, hour?: Int, minute?: Int, second?: Int, millisecond?: Int, offsetMinutes?: Int): Promise<Date, Error>",
        &[
            "year: Int",
            "month: Month",
            "day: Int",
            "hour?: Int",
            "minute?: Int",
            "second?: Int",
            "millisecond?: Int",
            "offsetMinutes?: Int",
        ],
        "Promise<Date, Error>",
    ),
    StdMember::method("getTimestamp", "getTimestamp(): Int", &[], "Int"),
    StdMember::method("getYear", "getYear(): Int", &[], "Int"),
    StdMember::method("getMonth", "getMonth(): Month", &[], "Month"),
    StdMember::method("getDay", "getDay(): Int", &[], "Int"),
    StdMember::method("getWeekday", "getWeekday(): Weekday", &[], "Weekday"),
    StdMember::method("getHour", "getHour(): Int", &[], "Int"),
    StdMember::method("getMinute", "getMinute(): Int", &[], "Int"),
    StdMember::method("getSecond", "getSecond(): Int", &[], "Int"),
    StdMember::method("getMillisecond", "getMillisecond(): Int", &[], "Int"),
    StdMember::method(
        "getTimezoneOffsetMinutes",
        "getTimezoneOffsetMinutes(): Int",
        &[],
        "Int",
    ),
    StdMember::method("toUtc", "toUtc(): Date", &[], "Date"),
    StdMember::method("toLocal", "toLocal(): Date", &[], "Date"),
    StdMember::method("toIsoString", "toIsoString(): String", &[], "String"),
    StdMember::method(
        "addMilliseconds",
        "addMilliseconds(milliseconds: Int): Date",
        &["milliseconds: Int"],
        "Date",
    ),
    StdMember::method(
        "withYear",
        "withYear(year: Int): Promise<Date, Error>",
        &["year: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withMonth",
        "withMonth(month: Month): Promise<Date, Error>",
        &["month: Month"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withDay",
        "withDay(day: Int): Promise<Date, Error>",
        &["day: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withHour",
        "withHour(hour: Int): Promise<Date, Error>",
        &["hour: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withMinute",
        "withMinute(minute: Int): Promise<Date, Error>",
        &["minute: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withSecond",
        "withSecond(second: Int): Promise<Date, Error>",
        &["second: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "withMillisecond",
        "withMillisecond(millisecond: Int): Promise<Date, Error>",
        &["millisecond: Int"],
        "Promise<Date, Error>",
    ),
    StdMember::method(
        "equals",
        "equals(other: Date): Boolean",
        &["other: Date"],
        "Boolean",
    ),
    StdMember::method(
        "compareTo",
        "compareTo(other: Date): Ordering",
        &["other: Date"],
        "Ordering",
    ),
    StdMember::method("hashCode", "hashCode(): Int", &[], "Int"),
    StdMember::method("toString", "toString(): String", &[], "String"),
];

const DATE_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/time",
    name: "Date",
    type_parameters: &[],
    index_read: None,
    bases: &["Equatable", "Comparable", "Hashable"],
    members: DATE_MEMBERS,
};

const PROCESS_MEMBERS: &[StdMember] = &[
    StdMember::static_method(
        "getCurrentProcess",
        "getCurrentProcess(): Process",
        &[],
        "Process",
    ),
    StdMember::method(
        "getArguments",
        "getArguments(): ReadonlyArray<String>",
        &[],
        "ReadonlyArray<String>",
    ),
    StdMember::method(
        "getEnvironmentVariable",
        "getEnvironmentVariable(name: String): Optional<String>",
        &["name: String"],
        "Optional<String>",
    ),
    StdMember::method(
        "getCurrentWorkingDirectory",
        "getCurrentWorkingDirectory(): String",
        &[],
        "String",
    ),
    StdMember::method("exit", "exit(code?: Int): never", &["code?: Int"], "never"),
];

const PROCESS_CONTRACT: StdTypeContract = StdTypeContract {
    specifier: "std/process",
    name: "Process",
    type_parameters: &[],
    index_read: None,
    bases: &[],
    members: PROCESS_MEMBERS,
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
    TIMER_CONTRACT,
    DATE_CONTRACT,
    PROCESS_CONTRACT,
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
