use tsp::stdlib::{
    contract_member, enum_member, export, type_contract, type_contract_for_export, StdMember,
    StdMemberKind, StdMemberVisibility, StdTypeContract,
};

fn contract(name: &str) -> StdTypeContract {
    type_contract(name).unwrap_or_else(|| panic!("missing {name} contract"))
}

fn member(owner: &str, name: &str, is_static: bool) -> StdMember {
    let contract = contract(owner);
    contract_member(contract, name, is_static)
        .unwrap_or_else(|| panic!("missing {owner}.{name}"))
        .1
}

fn member_names(owner: &str, is_static: bool) -> Vec<&'static str> {
    contract(owner)
        .members
        .iter()
        .filter(|member| member.is_static == is_static)
        .map(|member| member.name)
        .collect()
}

#[test]
fn exposes_required_collection_and_string_members() {
    let array = contract("Array");
    assert_eq!(array.specifier, "std/collections");
    assert_eq!(array.index_read, Some("T"));
    assert_eq!(
        array.bases,
        &["IndexReadable", "IndexWritable", "ReadonlyArray"]
    );
    assert_eq!(
        member_names("Array", false),
        vec![
            "constructor",
            "length",
            "get",
            "set",
            "at",
            "concat",
            "copyWithin",
            "entries",
            "every",
            "fill",
            "filter",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "flat",
            "flatMap",
            "forEach",
            "includes",
            "indexOf",
            "join",
            "keys",
            "lastIndexOf",
            "map",
            "pop",
            "push",
            "reduce",
            "reduceRight",
            "reverse",
            "shift",
            "slice",
            "some",
            "sort",
            "splice",
            "toReversed",
            "toSorted",
            "toSpliced",
            "toString",
            "unshift",
            "values",
            "with",
            "iterator",
        ]
    );
    assert_eq!(
        member_names("Array", true),
        vec!["from", "fromAsync", "isArray", "of"]
    );
    assert_eq!(
        member("Array", "at", false).signature,
        "at(index: Int): Optional<T>"
    );
    assert_eq!(member("Array", "length", false).return_type, Some("Int"));
    assert!(member("Array", "length", false).readonly);
    assert_eq!(
        contract_member(array, "get", false)
            .expect("Array declares get")
            .1
            .signature,
        "get(index: Int): T"
    );
    assert_eq!(
        contract_member(array, "set", false)
            .expect("Array declares set")
            .1
            .signature,
        "set(index: Int, value: T): void"
    );
    assert_eq!(
        member("Array", "iterator", false).return_type,
        Some("Iterator<T>")
    );
    assert_eq!(
        member("Array", "pop", false).signature,
        "pop(): Optional<T>"
    );
    assert_eq!(
        member("Array", "push", false).signature,
        "push(...items: T[]): Int"
    );
    assert_eq!(
        member("Array", "push", false).parameters,
        &["...items: T[]"]
    );

    let string = contract("String");
    assert_eq!(string.specifier, "std");
    assert_eq!(string.index_read, Some("String"));
    assert_eq!(
        string.bases,
        &[
            "Addition",
            "Equatable",
            "Comparable",
            "Hashable",
            "IndexReadable",
            "Iterable"
        ]
    );
    for name in ["length", "iterator"] {
        assert!(
            string.members.iter().any(|member| member.name == name),
            "missing String.{name}"
        );
    }
    for name in ["codeUnits", "codePoints", "graphemes"] {
        assert!(
            !string.members.iter().any(|member| member.name == name),
            "String.{name} must not be declared"
        );
    }
    assert_eq!(
        member("String", "length", false).signature,
        "readonly length: Int"
    );
}

#[test]
fn exposes_map_and_set_collection_members() {
    let map = contract("Map");
    assert_eq!(map.specifier, "std/collections");
    assert_eq!(map.type_parameters, &["K", "V"]);
    assert_eq!(map.index_read, Some("Optional<V>"));
    assert_eq!(map.bases, &["ReadonlyMap"]);
    assert_eq!(
        member_names("Map", false),
        vec![
            "constructor",
            "size",
            "clear",
            "delete",
            "entries",
            "forEach",
            "get",
            "getOrInsert",
            "getOrInsertComputed",
            "has",
            "keys",
            "set",
            "values",
            "iterator",
        ]
    );
    assert_eq!(member_names("Map", true), vec!["groupBy"]);
    assert_eq!(
        member("Map", "constructor", false).signature,
        "constructor<R = void>(iterable?: Nullable<Iterable<readonly [K, V], R>>)"
    );
    assert_eq!(
        member("Map", "get", false).signature,
        "get(key: K): Optional<V>"
    );
    assert_eq!(
        member("Map", "set", false).signature,
        "set(key: K, value: V): Map<K, V>"
    );
    assert_eq!(
        member("Map", "getOrInsert", false).signature,
        "getOrInsert(key: K, value: V): V"
    );
    assert_eq!(
        member("Map", "groupBy", true).signature,
        "groupBy<T, Key, R = void>(items: Iterable<T, R>, callback: IndexedCallback<T, Key>): Map<Key, Array<T>>"
    );
    assert_eq!(member("Map", "size", false).signature, "readonly size: Int");
    assert!(member("Map", "size", false).readonly);
    assert_eq!(member("Map", "clear", false).return_type, Some("void"));
    assert_eq!(member("Map", "delete", false).return_type, Some("Boolean"));
    assert_eq!(member("Map", "has", false).return_type, Some("Boolean"));

    let set = contract("Set");
    assert_eq!(set.specifier, "std/collections");
    assert_eq!(set.type_parameters, &["T"]);
    assert_eq!(set.bases, &["ReadonlySet"]);
    assert_eq!(
        member_names("Set", false),
        vec![
            "constructor",
            "size",
            "add",
            "clear",
            "delete",
            "difference",
            "entries",
            "forEach",
            "has",
            "intersection",
            "isDisjointFrom",
            "isSubsetOf",
            "isSupersetOf",
            "keys",
            "symmetricDifference",
            "union",
            "values",
            "iterator",
        ]
    );
    assert!(member_names("Set", true).is_empty());
    assert_eq!(
        member("Set", "constructor", false).signature,
        "constructor<R = void>(iterable?: Nullable<Iterable<T, R>>)"
    );
    assert_eq!(
        member("Set", "add", false).signature,
        "add(value: T): Set<T>"
    );
    assert_eq!(
        member("Set", "delete", false).signature,
        "delete(value: T): Boolean"
    );
    assert_eq!(
        member("Set", "has", false).signature,
        "has(value: T): Boolean"
    );
    assert_eq!(member("Set", "size", false).signature, "readonly size: Int");
    assert!(member("Set", "size", false).readonly);
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn exposes_object_weakref_and_error_members() {
    let is = member("Object", "is", true);
    assert_eq!(is.signature, "is(a: unknown, b: unknown): Boolean");
    assert_eq!(contract("Object").specifier, "std");

    let weak_ref = contract("WeakRef");
    assert_eq!(weak_ref.specifier, "std");
    assert_eq!(weak_ref.type_parameters, &["T extends Object"]);
    assert_eq!(
        member("WeakRef", "constructor", false).parameters,
        &["target: T"]
    );
    assert_eq!(
        member("WeakRef", "deref", false).signature,
        "deref(): Optional<T>"
    );
}

#[test]
fn exposes_abort_signal_without_removed_throw_helper() {
    let signal = contract("AbortSignal");
    assert_eq!(signal.specifier, "std/async");
    assert_eq!(
        member("AbortSignal", "aborted", false).signature,
        "readonly aborted: Boolean"
    );
    assert_eq!(
        member("AbortSignal", "reason", false).signature,
        "readonly reason: Optional<Error>"
    );
    assert!(
        contract_member(signal, "throwIfAborted", false).is_none(),
        "AbortSignal.throwIfAborted was removed from the specification"
    );
}

#[test]
fn exposes_promise_static_and_instance_contracts() {
    let promise = contract("Promise");
    assert_eq!(promise.specifier, "std/async");
    assert!(promise.type_parameters.contains(&"E extends Error = never"));
    assert_eq!(
        member_names("Promise", true),
        vec![
            "resolve",
            "reject",
            "all",
            "allSettled",
            "any",
            "race",
            "try",
            "withResolvers"
        ]
    );
    assert_eq!(
        member_names("Promise", false),
        vec!["constructor", "then", "catch", "finally"]
    );

    let reject = member("Promise", "reject", true);
    assert!(
        reject.signature.contains("E extends Error = never"),
        "Promise.reject must retain the rejection constraint: {}",
        reject.signature
    );
    assert_eq!(
        member("Promise", "resolve", true).signature,
        "resolve(): Promise<void>"
    );
    assert_eq!(
        member("Promise", "try", true).signature,
        "try<T, Args = []>(callback: PromiseCallback<T, Args>, ...args: Args): Promise<Awaited<T>, Error & AwaitedError<T>>"
    );
    assert_eq!(
        member("Promise", "withResolvers", true).signature,
        "withResolvers<T = unknown, E extends Error = never>(): PromiseWithResolvers<T, E>"
    );
    assert_eq!(
        member("Promise", "all", true).signature,
        "all<T, R = void>(values: Iterable<T, R>): Promise<Array<Awaited<T>>, Error & AwaitedError<T>>"
    );
    let all_settled = member("Promise", "allSettled", true);
    assert_eq!(
        all_settled.signature,
        "allSettled<T, R = void>(values: Iterable<T, R>): Promise<Array<PromiseSettledResult<Awaited<T>, Error & AwaitedError<T>>>, never>"
    );
    assert_eq!(
        all_settled.return_type,
        Some("Promise<Array<PromiseSettledResult<Awaited<T>, Error & AwaitedError<T>>>, never>")
    );
    assert_eq!(
        member("Promise", "any", true).signature,
        "any<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error>"
    );
    assert_eq!(
        member("Promise", "race", true).signature,
        "race<T, R = void>(values: Iterable<T, R>): Promise<Awaited<T>, Error & AwaitedError<T>>"
    );
    assert_eq!(
        member("Promise", "then", false).return_type,
        Some("Promise<Awaited<U | V>, Error & AwaitedError<U | V>>")
    );
    assert_eq!(
        member("Promise", "catch", false).return_type,
        Some("Promise<T, E>")
    );
    assert_eq!(
        member("Promise", "finally", false).return_type,
        Some("Promise<T, E | AwaitedError<U>>")
    );

    let settled = export("std/async", "PromiseSettledResult").expect("PromiseSettledResult export");
    assert!(settled.has_type() && settled.has_value());
    assert_eq!(
        settled.type_parameter_names,
        &["T", "E extends Error = never"]
    );
    assert_eq!(
        enum_member("std/async", "PromiseSettledResult", "Fulfilled")
            .expect("Fulfilled member")
            .fields[0]
            .name,
        "value"
    );
    assert_eq!(
        enum_member("std/async", "PromiseSettledResult", "Rejected")
            .expect("Rejected member")
            .fields[0]
            .name,
        "reason"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn exposes_iterator_resource_and_copy_protocols() {
    assert_eq!(contract("Iterator").specifier, "std/collections");
    assert_eq!(
        member("Iterator", "next", false).signature,
        "next(): Output"
    );
    assert_eq!(contract("Iterable").specifier, "std/collections");
    assert_eq!(
        member("Iterable", "iterator", false).signature,
        "iterator(): Iterator<T, R, Output>"
    );
    assert_eq!(contract("Generator").specifier, "std/collections");
    assert_eq!(
        contract("Generator").type_parameters,
        contract("Iterator").type_parameters
    );
    assert_eq!(
        contract("Generator").type_parameters,
        &[
            "T",
            "R = void",
            "Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>",
        ]
    );
    assert_eq!(
        contract("Generator").bases,
        &["Iterator", "Iterable", "Disposable"]
    );
    assert_eq!(
        member_names("Generator", false),
        vec!["dispose"],
        "the pending Generator signature must not duplicate Iterator/Iterable methods"
    );
    assert_eq!(
        contract_member(contract("Generator"), "next", false)
            .expect("Generator inherits Iterator.next")
            .0
            .name,
        "Iterator"
    );
    assert_eq!(
        contract_member(contract("Generator"), "iterator", false)
            .expect("Generator inherits Iterable.iterator")
            .0
            .name,
        "Iterable"
    );
    assert_eq!(
        contract_member(contract("Generator"), "dispose", false)
            .expect("Generator declares Disposable<void>.dispose")
            .1
            .signature,
        "dispose(): void"
    );

    assert_eq!(contract("Disposable").specifier, "std");
    assert_eq!(
        contract("Disposable").type_parameters,
        &["R extends Awaitable<void, Error> = Awaitable<void, Error>"]
    );
    assert_eq!(
        member("Disposable", "dispose", false).signature,
        "dispose(): R"
    );
    assert_eq!(contract("Hashable").bases, &["Equatable"]);
    assert_eq!(
        member("Hashable", "hashCode", false).signature,
        "hashCode(): Int"
    );
    let (owner, equals) = contract_member(contract("Hashable"), "equals", false)
        .expect("Hashable inherits Equatable.equals");
    assert_eq!(owner.name, "Equatable");
    assert_eq!(owner.specifier, "std/operator");
    assert_eq!(equals.signature, "equals(operand: Operand): Boolean");
    assert_eq!(
        member("Cloneable", "clone", false).signature,
        "clone(): Output"
    );
}

#[test]
fn exposes_abort_controller_as_a_disposable_contract() {
    let controller = contract("AbortController");
    assert_eq!(controller.specifier, "std/async");
    assert_eq!(controller.bases, &["Disposable"]);
    assert_eq!(
        member_names("AbortController", false),
        vec!["constructor", "signal", "abort", "dispose"]
    );
    assert_eq!(
        member("AbortController", "constructor", false).kind,
        StdMemberKind::Constructor
    );
    assert_eq!(
        member("AbortController", "signal", false).signature,
        "readonly signal: AbortSignal"
    );
    assert!(member("AbortController", "signal", false).readonly);
    assert_eq!(
        member("AbortController", "abort", false).signature,
        "abort(reason?: Error): void"
    );
    assert_eq!(
        member("AbortController", "abort", false).parameters,
        &["reason?: Error"]
    );
    assert_eq!(
        member("AbortController", "dispose", false).signature,
        "dispose(): void"
    );
    assert_eq!(
        contract_member(controller, "dispose", false)
            .expect("AbortController declares dispose")
            .0
            .name,
        "AbortController"
    );
}

#[test]
fn exposes_core_prelude_contracts_and_collection_base_contracts() {
    let indexed_array_source = contract("IndexedArraySource");
    assert_eq!(indexed_array_source.bases, &["IndexReadable"]);
    assert_eq!(
        member("IndexedArraySource", "length", false).signature,
        "readonly length: Int"
    );

    assert_eq!(
        contract("ReadonlyArray").bases,
        &["IndexedArraySource", "Iterable"]
    );
    assert_eq!(
        contract("ReadonlyMap").bases,
        &["IndexReadable", "ReadonlySetLike", "Iterable"]
    );
    assert_eq!(
        contract("ReadonlySet").bases,
        &["ReadonlySetLike", "Iterable"]
    );
    assert_eq!(
        member_names("ReadonlySetLike", false),
        vec!["size", "has", "keys"]
    );
    assert_eq!(
        contract("ReadonlySetLike").members[0].signature,
        "readonly size: Int"
    );

    let int = contract("Int");
    assert_eq!(
        int.bases,
        &[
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
            "Hashable"
        ]
    );
    for (name, signature) in [
        ("getMinValue", "getMinValue(): Int"),
        ("getMaxValue", "getMaxValue(): Int"),
        (
            "parse",
            "parse(text: String, radix?: Int): Promise<Int, Error>",
        ),
    ] {
        assert_eq!(member("Int", name, true).signature, signature);
    }
    for (name, signature) in [
        ("toString", "toString(radix?: Int): String"),
        ("toFloat", "toFloat(): Float"),
        ("toInt8", "toInt8(): Int.Int8"),
        ("toInt16", "toInt16(): Int.Int16"),
        ("toInt32", "toInt32(): Int.Int32"),
        ("toUInt8", "toUInt8(): Int.UInt8"),
        ("toUInt16", "toUInt16(): Int.UInt16"),
        ("toUInt32", "toUInt32(): Int.UInt32"),
        ("toUInt64", "toUInt64(): Int.UInt64"),
        ("add", "add(operand: Int): Int"),
        ("subtract", "subtract(operand: Int): Int"),
        ("multiply", "multiply(operand: Int): Int"),
        ("divide", "divide(operand: Int): Int"),
        ("remainder", "remainder(operand: Int): Int"),
        ("exponentiate", "exponentiate(operand: Int): Int"),
        ("bitwiseAnd", "bitwiseAnd(operand: Int): Int"),
        ("bitwiseOr", "bitwiseOr(operand: Int): Int"),
        ("bitwiseXor", "bitwiseXor(operand: Int): Int"),
        ("leftShift", "leftShift(operand: Int): Int"),
        ("rightShift", "rightShift(operand: Int): Int"),
        (
            "unsignedRightShift",
            "unsignedRightShift(operand: Int): Int",
        ),
        ("positive", "positive(): Int"),
        ("negate", "negate(): Int"),
        ("bitwiseNot", "bitwiseNot(): Int"),
        ("equals", "equals(operand: Int): Boolean"),
        ("compareTo", "compareTo(operand: Int): Ordering"),
        ("hashCode", "hashCode(): Int"),
    ] {
        assert_eq!(member("Int", name, false).signature, signature);
    }

    let float = contract("Float");
    assert_eq!(
        float.bases,
        &[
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
            "Hashable"
        ]
    );
    for (name, signature) in [
        ("getEpsilon", "getEpsilon(): Float"),
        ("getMinValue", "getMinValue(): Float"),
        ("getMaxValue", "getMaxValue(): Float"),
        ("getNaN", "getNaN(): Float"),
        ("getPositiveInfinity", "getPositiveInfinity(): Float"),
        ("getNegativeInfinity", "getNegativeInfinity(): Float"),
        ("parse", "parse(text: String): Promise<Float, Error>"),
    ] {
        assert_eq!(member("Float", name, true).signature, signature);
    }
    for (name, signature) in [
        ("isFinite", "isFinite(): Boolean"),
        ("isNaN", "isNaN(): Boolean"),
        ("isInteger", "isInteger(): Boolean"),
        (
            "toExponential",
            "toExponential(fractionDigits?: Int): String",
        ),
        ("toFixed", "toFixed(fractionDigits?: Int): String"),
        ("toPrecision", "toPrecision(precision?: Int): String"),
        ("toString", "toString(radix?: Int): String"),
        ("toInt", "toInt(): Int"),
        ("add", "add(operand: Float): Float"),
        ("subtract", "subtract(operand: Float): Float"),
        ("multiply", "multiply(operand: Float): Float"),
        ("divide", "divide(operand: Float): Float"),
        ("remainder", "remainder(operand: Float): Float"),
        ("exponentiate", "exponentiate(operand: Float): Float"),
        ("positive", "positive(): Float"),
        ("negate", "negate(): Float"),
        ("equals", "equals(operand: Float): Boolean"),
        ("compareTo", "compareTo(operand: Float): Ordering"),
        ("hashCode", "hashCode(): Int"),
    ] {
        assert_eq!(member("Float", name, false).signature, signature);
    }

    let boolean = contract("Boolean");
    assert_eq!(boolean.bases, &["LogicalNot", "Equatable", "Hashable"]);
    for (name, signature) in [
        ("toString", "toString(): String"),
        ("not", "not(): Boolean"),
        ("equals", "equals(operand: Boolean): Boolean"),
        ("hashCode", "hashCode(): Int"),
    ] {
        assert_eq!(member("Boolean", name, false).signature, signature);
    }

    assert_eq!(
        member("Error", "toString", false).signature,
        "toString(): String"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn assigns_required_contracts_to_their_standard_modules() {
    for (name, specifier) in [
        ("Array", "std/collections"),
        ("Map", "std/collections"),
        ("Set", "std/collections"),
        ("String", "std"),
        ("Object", "std"),
        ("WeakRef", "std"),
        ("AbortController", "std/async"),
        ("AbortSignal", "std/async"),
        ("Promise", "std/async"),
        ("Iterator", "std/collections"),
        ("Iterable", "std/collections"),
        ("Generator", "std/collections"),
        ("Disposable", "std"),
        ("Hashable", "std"),
        ("Cloneable", "std"),
    ] {
        let contract = contract(name);
        assert_eq!(contract.specifier, specifier, "{name} module ownership");
        assert!(
            export(specifier, name).is_some(),
            "{name} must be exported from {specifier}"
        );
        for base in contract.bases {
            assert!(
                !base.contains("Union<") && !base.contains("Intersection<"),
                "{name} base uses removed utility type syntax: {base}"
            );
        }
    }
    assert!(export("std/async", "PromiseSettledResult").is_some());
}

#[test]
fn keeps_member_contracts_public_and_spec_syntax_clean() {
    for contract in tsp::stdlib::STD_MEMBER_CONTRACTS {
        assert!(!contract.specifier.is_empty());
        assert!(!contract.name.is_empty());
        for type_parameter in contract.type_parameters {
            assert!(
                !type_parameter.contains("Union<") && !type_parameter.contains("Intersection<"),
                "{}.<{}> uses removed utility type syntax",
                contract.name,
                type_parameter
            );
        }
        if let Some(index_read) = contract.index_read {
            assert!(
                !index_read.contains("Union<") && !index_read.contains("Intersection<"),
                "{} index read uses removed utility type syntax: {index_read}",
                contract.name
            );
        }
        for member in contract.members {
            assert_eq!(member.visibility, StdMemberVisibility::Public);
            assert!(
                !member.signature.contains("Union<") && !member.signature.contains("Intersection<"),
                "{}.{} uses removed utility type syntax: {}",
                contract.name,
                member.name,
                member.signature
            );
            for parameter in member.parameters {
                assert!(
                    !parameter.contains("Union<") && !parameter.contains("Intersection<"),
                    "{}.{} parameter uses removed utility type syntax: {parameter}",
                    contract.name,
                    member.name
                );
            }
            if let Some(return_type) = member.return_type {
                assert!(
                    !return_type.contains("Union<") && !return_type.contains("Intersection<"),
                    "{}.{} return type uses removed utility type syntax: {return_type}",
                    contract.name,
                    member.name
                );
            }
            if member.kind == StdMemberKind::Method {
                assert!(member.signature.contains('('));
            }
        }
    }

    let operator_methods = [
        ("Addition", "add"),
        ("Subtraction", "subtract"),
        ("Multiplication", "multiply"),
        ("Division", "divide"),
        ("Remainder", "remainder"),
        ("Exponentiation", "exponentiate"),
        ("BitwiseAnd", "bitwiseAnd"),
        ("BitwiseOr", "bitwiseOr"),
        ("BitwiseXor", "bitwiseXor"),
        ("LeftShift", "leftShift"),
        ("RightShift", "rightShift"),
        ("UnsignedRightShift", "unsignedRightShift"),
        ("Positive", "positive"),
        ("Negation", "negate"),
        ("LogicalNot", "not"),
        ("BitwiseNot", "bitwiseNot"),
        ("Equatable", "equals"),
        ("Comparable", "compareTo"),
        ("IndexReadable", "get"),
        ("IndexWritable", "set"),
    ];
    for (owner, method) in operator_methods {
        let contract = type_contract_for_export("std/operator", owner)
            .unwrap_or_else(|| panic!("missing std/operator contract for {owner}"));
        assert!(
            contract_member(contract, method, false).is_some(),
            "missing operator member {owner}.{method}"
        );
    }
}
