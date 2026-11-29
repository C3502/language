use tsp::stdlib::{
    contract_member, enum_members, export, export_by_name, module_exports, operator_protocols,
    type_contract, type_contract_for_export, StdEnumMemberKind, StdEnumMemberValue, StdExportKind,
    StdMemberKind, StdMemberVisibility,
};

fn enum_member_names(specifier: &str, name: &str) -> Vec<&'static str> {
    enum_members(specifier, name)
        .unwrap_or_else(|| panic!("missing `{specifier}` enum `{name}`"))
        .iter()
        .map(|member| member.name)
        .collect()
}

fn assert_export(specifier: &str, name: &str, kind: StdExportKind, arity: Option<(usize, usize)>) {
    let found =
        export(specifier, name).unwrap_or_else(|| panic!("`{specifier}` must export `{name}`"));
    assert_eq!(found.name, name);
    assert_eq!(found.kind, kind, "{specifier}.{name} export kind");
    assert_eq!(found.type_arguments, arity, "{specifier}.{name} type arity");
}

fn assert_member_signature(owner: &str, name: &str, is_static: bool, signature: &str) {
    let contract = type_contract(owner).unwrap_or_else(|| panic!("missing contract for `{owner}`"));
    let member = contract_member(contract, name, is_static)
        .unwrap_or_else(|| panic!("missing `{owner}.{name}` member contract"))
        .1;
    assert_eq!(member.signature, signature, "{owner}.{name} signature");
    assert_eq!(member.visibility, StdMemberVisibility::Public);
}

fn assert_method_signature(owner: &str, name: &str, is_static: bool, signature: &str) {
    assert_member_signature(owner, name, is_static, signature);
    let contract = type_contract(owner).unwrap_or_else(|| panic!("missing contract for `{owner}`"));
    let member = contract_member(contract, name, is_static).unwrap().1;
    assert_eq!(member.kind, StdMemberKind::Method, "{owner}.{name} kind");
}

fn assert_constructor_signature(owner: &str, signature: &str) {
    assert_member_signature(owner, "constructor", false, signature);
    let contract = type_contract(owner).unwrap_or_else(|| panic!("missing contract for `{owner}`"));
    let member = contract_member(contract, "constructor", false).unwrap().1;
    assert_eq!(member.kind, StdMemberKind::Constructor);
}

#[test]
fn std_module_exports_match_confirmed_placement() {
    for name in [
        "Number",
        "String",
        "Boolean",
        "BigInt",
        "Symbol",
        "Object",
        "Error",
        "SuppressedError",
        "AggregateError",
        "RegExp",
        "Union",
        "Intersection",
        "Optional",
        "Nullable",
        "Nullish",
        "Disposable",
        "WeakRef",
        "Cloneable",
        "Hashable",
        "LogicalNot",
        "Ordering",
    ] {
        assert!(export("std", name).is_some(), "missing std.{name}");
    }

    for (specifier, name) in [
        ("std/collections", "Array"),
        ("std/collections", "ReadonlyArray"),
        ("std/collections", "Map"),
        ("std/collections", "Set"),
        ("std/collections", "Iterator"),
        ("std/collections", "Iterable"),
        ("std/collections", "Generator"),
        ("std/collections", "IteratorResult"),
        ("std/async", "Promise"),
        ("std/async", "Awaitable"),
        ("std/async", "Awaited"),
        ("std/async", "AwaitedError"),
        ("std/async", "AbortController"),
        ("std/async", "AbortSignal"),
        ("std/binary", "ArrayBuffer"),
        ("std/binary", "SharedArrayBuffer"),
        ("std/binary", "DataView"),
        ("std/binary", "TypedArray"),
        ("std/binary", "Atomics"),
        ("std/binary", "TextEncoder"),
        ("std/binary", "TextDecoder"),
        ("std/binary", "Base64"),
        ("std/utils", "Math"),
        ("std/utils", "Date"),
        ("std/utils", "JSON"),
        ("std/utils", "console"),
        ("std/ast", "TypeChecker"),
        ("std/ast", "useMacroContext"),
    ] {
        assert!(
            export(specifier, name).is_some(),
            "missing {specifier}.{name}"
        );
    }

    for (specifier, name) in [
        ("std", "Array"),
        ("std", "Promise"),
        ("std", "JSON"),
        ("std/collections", "TextEncoder"),
        ("std/binary", "JSON"),
        ("std/utils", "Uint8Array"),
    ] {
        assert!(
            export(specifier, name).is_none(),
            "{name} must not be exported from {specifier}"
        );
    }

    assert_eq!(module_exports("std/core"), None);
    assert_eq!(module_exports("std/text"), None);
    assert_eq!(module_exports("std/compiler"), None);
}

#[test]
fn prelude_members_are_the_six_confirmed_std_declarations() {
    const EXPECTED: [&str; 6] = ["Number", "String", "Boolean", "BigInt", "Symbol", "Object"];

    assert_eq!(tsp::stdlib::PRELUDE_VALUES, EXPECTED);
    assert_eq!(tsp::stdlib::PRELUDE_TYPES, EXPECTED);
    for name in EXPECTED {
        assert_eq!(export_by_name(name).map(|found| found.name), Some(name));
        assert!(export("std", name).is_some());
    }
    for name in ["Array", "Promise", "Error", "RegExp", "Optional"] {
        assert!(
            export_by_name(name).is_some(),
            "{name} still needs an import"
        );
        assert!(!tsp::stdlib::PRELUDE_VALUES.contains(&name));
    }
    assert_eq!(
        tsp::stdlib::LANGUAGE_TYPES,
        ["unknown", "never", "void", "null", "undefined"]
    );
}

#[test]
fn confirmed_generic_export_arities_are_stable() {
    assert_export(
        "std",
        "SuppressedError",
        StdExportKind::TypeAndValue,
        Some((0, 2)),
    );
    assert_export("std", "WeakRef", StdExportKind::TypeAndValue, Some((1, 1)));
    assert_export("std", "Cloneable", StdExportKind::Type, Some((0, 1)));
    assert_export("std", "Hashable", StdExportKind::Type, Some((0, 0)));
    assert_export("std", "LogicalNot", StdExportKind::Type, Some((0, 0)));
    assert_export(
        "std/collections",
        "Generator",
        StdExportKind::Type,
        Some((1, 3)),
    );

    let suppressed = export("std", "SuppressedError").unwrap();
    assert!(suppressed.constructible);
    let weak_ref = export("std", "WeakRef").unwrap();
    assert!(weak_ref.constructible);
}

#[test]
fn confirmed_enum_members_and_values_match_the_spec() {
    assert_eq!(
        enum_member_names("std", "Ordering"),
        ["Less", "Equal", "Greater", "Unordered"]
    );
    for (name, value) in ["Less", "Equal", "Greater", "Unordered"]
        .into_iter()
        .zip([0, 1, 2, 3])
    {
        let member = tsp::stdlib::enum_member("std", "Ordering", name).unwrap();
        assert_eq!(member.kind, StdEnumMemberKind::Constant);
        assert_eq!(member.value, Some(StdEnumMemberValue::Number(value)));
    }

    assert_eq!(
        enum_member_names("std/collections", "IteratorResult"),
        ["Yield", "Done"]
    );
    for name in ["Yield", "Done"] {
        let member = tsp::stdlib::enum_member("std/collections", "IteratorResult", name).unwrap();
        assert_eq!(member.kind, StdEnumMemberKind::Tagged);
        assert_eq!(member.fields.len(), 1);
        assert_eq!(member.fields[0].name, "value");
    }

    assert!(!tsp::stdlib::has_enum_member(
        "std",
        "Ordering",
        "Ascending"
    ));
}

#[test]
fn confirmed_contract_signatures_match_the_spec() {
    let suppressed = type_contract_for_export("std", "SuppressedError").unwrap();
    assert_eq!(
        suppressed.type_parameters,
        ["E extends Error = Error", "S extends Error = Error"]
    );
    assert_eq!(suppressed.bases, ["Error"]);
    assert_member_signature("SuppressedError", "error", false, "readonly error: E");
    assert_member_signature(
        "SuppressedError",
        "suppressed",
        false,
        "readonly suppressed: S",
    );
    assert_constructor_signature("SuppressedError", "constructor(error: E, suppressed: S)");

    let weak_ref = type_contract_for_export("std", "WeakRef").unwrap();
    assert_eq!(weak_ref.type_parameters, ["T extends Object"]);
    assert_constructor_signature("WeakRef", "constructor(target: T)");
    assert_method_signature("WeakRef", "deref", false, "deref(): Optional<T>");

    let hashable = type_contract_for_export("std", "Hashable").unwrap();
    assert_eq!(hashable.bases, ["Equatable"]);
    assert_method_signature("Hashable", "hashCode", false, "hashCode(): Number");
    assert_method_signature(
        "Equatable",
        "equals",
        false,
        "equals(operand: Operand): Boolean",
    );

    let cloneable = type_contract_for_export("std", "Cloneable").unwrap();
    assert_eq!(cloneable.type_parameters, ["Output = this"]);
    assert_method_signature("Cloneable", "clone", false, "clone(): Output");

    let string = type_contract_for_export("std", "String").unwrap();
    assert_eq!(string.index_read, Some("String"));
    for name in ["codeUnits", "codePoints", "graphemes"] {
        assert!(
            string.members.iter().any(|member| member.name == name),
            "String.{name} must be declared"
        );
    }

    assert_method_signature("Object", "is", true, "is(a: unknown, b: unknown): Boolean");
    assert_method_signature("LogicalNot", "not", false, "not(): Boolean");

    let generator = type_contract_for_export("std/collections", "Generator").unwrap();
    assert_eq!(generator.bases, ["Iterator", "Iterable", "Disposable"]);
    assert_method_signature("Generator", "dispose", false, "dispose(): void");
    assert_method_signature("Iterator", "next", false, "next(): Output");
    assert_method_signature(
        "Iterable",
        "iterator",
        false,
        "iterator(): Iterator<T, R, Output>",
    );
    assert_method_signature("Disposable", "dispose", false, "dispose(): R");
}

#[test]
fn binary_and_utils_exports_use_confirmed_modules() {
    for name in [
        "Int8Array",
        "Uint8Array",
        "Uint8ClampedArray",
        "Int16Array",
        "Uint16Array",
        "Int32Array",
        "Uint32Array",
        "Float16Array",
        "Float32Array",
        "Float64Array",
        "BigInt64Array",
        "BigUint64Array",
    ] {
        assert!(
            export("std/binary", name).is_some(),
            "missing std/binary.{name}"
        );
    }
    for name in ["Math", "Date", "JSON", "console"] {
        assert!(
            export("std/utils", name).is_some(),
            "missing std/utils.{name}"
        );
    }
}

#[test]
fn operator_protocol_table_has_the_confirmed_twenty_members() {
    assert_eq!(
        operator_protocols(),
        [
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
        ]
    );
}
