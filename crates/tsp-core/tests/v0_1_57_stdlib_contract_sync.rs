use tsp::stdlib::{
    contract_member, enum_members, export, export_by_name, is_constructor, module_exports,
    operator_protocols, type_contract, type_contract_for_export, StdEnumMemberKind,
    StdEnumMemberValue, StdExportKind, StdMemberKind, StdMemberVisibility,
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

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn std_module_exports_match_confirmed_placement() {
    for name in [
        "Int",
        "String",
        "Boolean",
        "BigInt",
        "Object",
        "Error",
        "RegExp",
        "WeakRef",
        "AnnotationRetention",
        "Evaluation",
        "Platform",
        "Architecture",
    ] {
        assert!(export("std", name).is_some(), "missing std.{name}");
    }

    for (specifier, name) in [
        ("std/types", "Optional"),
        ("std/types", "Nullable"),
        ("std/types", "Nullish"),
        ("std/types", "NonNullable"),
        ("std/types", "Exclude"),
        ("std/types", "Extract"),
        ("std/types", "Callable"),
        ("std/types", "Parameters"),
        ("std/types", "ReturnType"),
        ("std/types", "Constructor"),
        ("std/types", "InstanceType"),
        ("std/types", "ConstructorParameters"),
        ("std/types", "Awaitable"),
        ("std/types", "Awaited"),
        ("std/types", "AwaitedError"),
        ("std/types", "Disposable"),
        ("std/types", "Cloneable"),
        ("std/types", "Hashable"),
        ("std/operator", "Ordering"),
        ("std/collections", "Array"),
        ("std/collections", "ReadonlyArray"),
        ("std/collections", "Map"),
        ("std/collections", "Set"),
        ("std/collections", "Iterator"),
        ("std/collections", "Iterable"),
        ("std/collections", "Generator"),
        ("std/collections", "IteratorResult"),
        ("std/async", "Promise"),
        ("std/async", "AbortController"),
        ("std/async", "AbortSignal"),
        ("std/math", "getPi"),
        ("std/math", "absolute"),
        ("std/time", "Date"),
        ("std/time", "Month"),
        ("std/time", "Weekday"),
        ("std/encoding", "Json"),
        ("std/encoding", "JsonValue"),
        ("std/encoding", "Base64"),
        ("std/encoding", "TextEncoding"),
        ("std/process", "Console"),
        ("std/process", "Process"),
        ("std/ast", "DiagnosticSeverity"),
        ("std/ast", "ClassDeclaration"),
        ("std/ast", "Type"),
        ("std/ast", "TypeChecker"),
        ("std/ast", "useMacroContext"),
    ] {
        assert!(
            export(specifier, name).is_some(),
            "missing {specifier}.{name}"
        );
    }

    for (specifier, name) in [
        ("std", "Ordering"),
        ("std", "Symbol"),
        ("std", "AnnotationRetention"),
        ("std", "Optional"),
        ("std", "Nullable"),
        ("std", "Nullish"),
        ("std", "Constructor"),
        ("std", "InstanceType"),
        ("std", "ConstructorParameters"),
        ("std", "Disposable"),
        ("std", "Cloneable"),
        ("std", "Hashable"),
        ("std/async", "Awaitable"),
        ("std/async", "Awaited"),
        ("std/async", "AwaitedError"),
        ("std", "Array"),
        ("std", "Promise"),
        ("std", "JSON"),
        ("std/collections", "TextEncoder"),
        ("std/binary", "JSON"),
        ("std/utils", "Math"),
        ("std/utils", "Date"),
        ("std/utils", "JSON"),
        ("std/utils", "Uint8Array"),
        ("std/utils", "console"),
        ("std", "Transparent"),
        ("std", "Union"),
        ("std", "Intersection"),
        ("std/ast", "Transparent"),
    ] {
        assert!(
            export(specifier, name).is_none(),
            "{name} must not be exported from {specifier}"
        );
    }

    assert_eq!(module_exports("std/core"), None);
    assert_eq!(module_exports("std/operators"), None);
    assert_eq!(module_exports("std/text"), None);
    assert_eq!(module_exports("std/compiler"), None);
}

#[test]
fn prelude_members_are_the_six_confirmed_std_declarations() {
    const EXPECTED: [&str; 6] = ["Int", "Float", "String", "Boolean", "Object", "RegExp"];

    assert_eq!(tsp::stdlib::PRELUDE_VALUES, EXPECTED);
    assert_eq!(tsp::stdlib::PRELUDE_TYPES, EXPECTED);
    for name in EXPECTED {
        assert_eq!(export_by_name(name).map(|found| found.name), Some(name));
        assert!(export("std", name).is_some());
    }
    for name in ["Array", "Promise", "Error", "Optional", "Awaitable"] {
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
    assert_export("std/types", "Cloneable", StdExportKind::Type, Some((0, 1)));
    assert_export("std/types", "Hashable", StdExportKind::Type, Some((0, 0)));
    assert_export(
        "std/operator",
        "LogicalNot",
        StdExportKind::Type,
        Some((0, 0)),
    );
    assert_export("std/types", "Optional", StdExportKind::Type, Some((1, 1)));
    assert_export("std/types", "Nullable", StdExportKind::Type, Some((1, 1)));
    assert_export("std/types", "Nullish", StdExportKind::Type, Some((1, 1)));
    assert_export(
        "std/types",
        "NonNullable",
        StdExportKind::Type,
        Some((1, 1)),
    );
    assert_export("std/types", "Exclude", StdExportKind::Type, Some((2, 2)));
    assert_export("std/types", "Extract", StdExportKind::Type, Some((2, 2)));
    assert_export("std/types", "Callable", StdExportKind::Type, Some((2, 2)));
    assert_export("std/types", "Parameters", StdExportKind::Type, Some((1, 1)));
    assert_export("std/types", "ReturnType", StdExportKind::Type, Some((1, 1)));
    assert_export(
        "std/types",
        "Constructor",
        StdExportKind::Type,
        Some((1, 2)),
    );
    assert_export(
        "std/types",
        "InstanceType",
        StdExportKind::Type,
        Some((1, 1)),
    );
    assert_export(
        "std/types",
        "ConstructorParameters",
        StdExportKind::Type,
        Some((1, 1)),
    );
    assert_export(
        "std/collections",
        "Generator",
        StdExportKind::Type,
        Some((1, 3)),
    );
    assert_export(
        "std/collections",
        "IteratorResult",
        StdExportKind::TypeAndValue,
        Some((1, 2)),
    );
    assert_export("std/types", "Awaitable", StdExportKind::Type, Some((1, 2)));
    assert_export("std/types", "Awaited", StdExportKind::Type, Some((1, 1)));
    assert_export(
        "std/types",
        "AwaitedError",
        StdExportKind::Type,
        Some((1, 1)),
    );
    assert_export("std/types", "Disposable", StdExportKind::Type, Some((0, 1)));
}

#[test]
fn type_only_core_aliases_resolve_as_types_and_reject_value_imports() {
    let accepted = tsp::check(
        r#"
import type { Awaitable, Nullable, Nullish, Optional } from "std/types"

const optional: Optional<Int> = undefined
const nullable: Nullable<Int> = null
const nullish: Nullish<Int> = optional
type Ready = Awaitable<Int>
"#,
    );
    assert!(
        accepted.diagnostics.is_empty(),
        "type-only aliases should resolve in type positions: {:?}",
        accepted.diagnostics
    );

    let rejected = tsp::check(
        r#"
import { Optional } from "std/types"
type Value = Optional<Int>
"#,
    );
    assert!(
        rejected.diagnostics.iter().any(|diagnostic| {
            diagnostic
                .diagnostic
                .message
                .contains("`Optional` is a type-only export")
        }),
        "value imports of type-only aliases should be rejected: {:?}",
        rejected.diagnostics
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn confirmed_enum_members_and_values_match_the_spec() {
    assert_eq!(
        enum_member_names("std/operator", "Ordering"),
        ["Less", "Equal", "Greater", "Unordered"]
    );
    for (name, value) in ["Less", "Equal", "Greater", "Unordered"]
        .into_iter()
        .zip([0, 1, 2, 3])
    {
        let member = tsp::stdlib::enum_member("std/operator", "Ordering", name).unwrap();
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

    for name in ["Optional", "Nullable", "Nullish", "Awaitable"] {
        let export = export_by_name(name).expect("union alias export");
        let expected_type_arguments = if name == "Awaitable" {
            Some((1, 2))
        } else {
            Some((1, 1))
        };
        assert_eq!(export.type_arguments, expected_type_arguments);
        assert_eq!(export.kind, StdExportKind::Type);
        assert!(!export.has_value());
        assert!(enum_members("std/types", name).is_none());
    }
    let retention =
        tsp::stdlib::export("std", "AnnotationRetention").expect("AnnotationRetention export");
    assert_eq!(retention.kind, StdExportKind::TypeAndValue);
    assert!(export("std", "AnnotationRetention").is_none());
    assert_eq!(
        enum_member_names("std", "AnnotationRetention"),
        ["Source", "Binary", "Runtime"]
    );

    assert!(!tsp::stdlib::has_enum_member(
        "std/operator",
        "Ordering",
        "Ascending"
    ));
}

#[test]
fn confirmed_contract_signatures_match_the_spec() {
    let hashable = type_contract_for_export("std/types", "Hashable").unwrap();
    assert_eq!(hashable.bases, ["Equatable"]);
    assert_method_signature("Hashable", "hashCode", false, "hashCode(): Int");
    assert_method_signature(
        "Equatable",
        "equals",
        false,
        "equals(operand: Operand): Boolean",
    );

    let cloneable = type_contract_for_export("std/types", "Cloneable").unwrap();
    assert_eq!(cloneable.type_parameters, ["Output = this"]);
    assert_method_signature("Cloneable", "clone", false, "clone(): Output");

    let string = type_contract_for_export("std", "String").unwrap();
    assert_eq!(string.index_read, Some("String"));
    for name in ["codeUnits", "codePoints", "graphemes"] {
        assert!(
            !string.members.iter().any(|member| member.name == name),
            "String.{name} must not be declared"
        );
    }

    let object = type_contract_for_export("std", "Object").unwrap();
    assert!(
        object.members.is_empty(),
        "Object exposes no static or instance methods"
    );
    let error = type_contract_for_export("std", "Error").unwrap();
    assert!(contract_member(error, "name", false).is_some());
    assert!(contract_member(error, "message", false).is_some());
    assert!(contract_member(error, "cause", false).is_some());
    assert!(contract_member(error, "stack", false).is_some());
    assert!(contract_member(error, "constructor", false).is_some());
    assert_method_signature("Error", "toString", false, "toString(): String");
    assert_method_signature("LogicalNot", "not", false, "not(): Boolean");

    let generator = type_contract_for_export("std/collections", "Generator").unwrap();
    assert_eq!(
        generator.type_parameters,
        [
            "T",
            "R = void",
            "Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>",
        ]
    );
    assert_eq!(generator.bases, ["Iterator", "Iterable", "Disposable"]);
    assert_method_signature("Generator", "dispose", false, "dispose(): void");
    assert_method_signature("Iterator", "next", false, "next(): Output");
    assert_method_signature(
        "Iterable",
        "iterator",
        false,
        "iterator(): Iterator<T, R, Output>",
    );
    let disposable = type_contract_for_export("std/types", "Disposable").unwrap();
    assert!(disposable
        .members
        .iter()
        .any(|member| member.name == "dispose"));
    assert_method_signature("Disposable", "dispose", false, "dispose(): R");

    let array = type_contract_for_export("std/collections", "Array").unwrap();
    assert_eq!(
        array.bases,
        [
            "ReadonlyArray",
            "IndexReadable",
            "IndexWritable",
            "Iterable",
            "Cloneable"
        ]
    );
    assert_eq!(array.index_read, Some("T"));
    let length = contract_member(array, "length", false).unwrap().1;
    assert_eq!(length.signature, "readonly length: Int");
    assert!(length.readonly);
    assert_method_signature("Array", "get", false, "get(index: Int): T");
    assert_method_signature("Array", "set", false, "set(index: Int, value: T): void");

    let map = type_contract_for_export("std/collections", "Map").unwrap();
    assert_eq!(
        map.bases,
        ["ReadonlyMap", "ReadonlySetLike", "Iterable", "Cloneable"]
    );
    let set = type_contract_for_export("std/collections", "Set").unwrap();
    assert_eq!(
        set.bases,
        ["ReadonlySet", "ReadonlySetLike", "Iterable", "Cloneable"]
    );

    let string = type_contract_for_export("std", "String").unwrap();
    assert_eq!(
        string.bases,
        [
            "Addition",
            "Equatable",
            "Comparable",
            "Hashable",
            "IndexReadable",
            "Iterable"
        ]
    );

    let int = type_contract_for_export("std", "Int").unwrap();
    assert_eq!(
        int.bases,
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
            "BitwiseNot",
            "Equatable",
            "Comparable",
            "Hashable"
        ]
    );
    assert_method_signature("Int", "toString", false, "toString(radix?: Int): String");
    assert_method_signature("Int", "hashCode", false, "hashCode(): Int");

    let float = type_contract_for_export("std", "Float").unwrap();
    assert_eq!(
        float.bases,
        [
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
    assert_method_signature(
        "Float",
        "toExponential",
        false,
        "toExponential(fractionDigits?: Int): String",
    );
    assert_method_signature("Float", "toInt", false, "toInt(): Int");

    let boolean = type_contract_for_export("std", "Boolean").unwrap();
    assert_eq!(boolean.bases, ["LogicalNot", "Equatable", "Hashable"]);
    assert_method_signature("Boolean", "toString", false, "toString(): String");

    let awaitable = export("std/types", "Awaitable").unwrap();
    assert_eq!(awaitable.type_arguments, Some((1, 2)));
    assert!(enum_members("std/types", "Awaitable").is_none());
    let iterator_result = export("std/collections", "IteratorResult").unwrap();
    assert_eq!(iterator_result.type_parameter_names, ["T", "R = void"]);

    let controller = type_contract_for_export("std/async", "AbortController").unwrap();
    assert_eq!(controller.bases, ["Disposable"]);
    assert_method_signature(
        "AbortController",
        "abort",
        false,
        "abort(reason?: Error): void",
    );
    assert_method_signature("AbortController", "dispose", false, "dispose(): void");
    assert_member_signature(
        "AbortController",
        "signal",
        false,
        "readonly signal: AbortSignal",
    );
    assert_constructor_signature("AbortController", "constructor()");
}

#[test]
fn math_time_and_encoding_exports_use_confirmed_modules() {
    for name in [
        "getEulerNumber",
        "getPi",
        "getNaturalLogarithmOf2",
        "getNaturalLogarithmOf10",
        "getLogarithm2OfE",
        "getLogarithm10OfE",
        "getSquareRootOf2",
        "getSquareRootOfHalf",
        "absolute",
        "sign",
        "minimum",
        "maximum",
        "clamp",
        "ceiling",
        "floor",
        "round",
        "truncate",
        "power",
        "squareRoot",
        "cubeRoot",
        "hypotenuse",
        "sumPrecise",
        "exponential",
        "exponentialMinusOne",
        "naturalLogarithm",
        "naturalLogarithmOnePlus",
        "logarithm2",
        "logarithm10",
        "sine",
        "cosine",
        "tangent",
        "arcSine",
        "arcCosine",
        "arcTangent",
        "arcTangent2",
        "hyperbolicSine",
        "hyperbolicCosine",
        "hyperbolicTangent",
        "inverseHyperbolicSine",
        "inverseHyperbolicCosine",
        "inverseHyperbolicTangent",
        "random",
    ] {
        assert!(
            export("std/math", name).is_some(),
            "missing std/math.{name}"
        );
    }
    assert_eq!(
        export("std/time", "Date").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert_eq!(
        export("std/time", "Month").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert_eq!(
        export("std/time", "Weekday").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert!(export("std/encoding", "Json").unwrap().namespace);
    assert!(export("std/encoding", "Base64").unwrap().namespace);
    assert!(export("std/encoding", "TextEncoding").unwrap().namespace);
    assert_eq!(
        export("std/encoding", "JsonValue").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert_eq!(
        export("std/encoding", "TextEncoding").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert_eq!(
        export("std/process", "Process").unwrap().kind,
        StdExportKind::TypeAndValue
    );
    assert!(export("std/utils", "Math").is_none());
    assert!(export("std/binary", "Base64").is_none());
}

#[test]
fn operator_protocol_table_has_the_confirmed_twenty_members() {
    for &name in operator_protocols() {
        assert!(export("std", name).is_none(), "unexpected std.{name}");
        assert_eq!(
            export("std/operator", name).unwrap().kind,
            StdExportKind::Type,
            "{name} export kind"
        );
        assert!(type_contract_for_export("std", name).is_none(), "{name}");
    }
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

#[test]
fn process_console_is_a_module_value_and_not_constructible() {
    let console = export_by_name("Console").expect("Console must be globally discoverable");
    assert_eq!(console.name, "Console");
    assert_eq!(console.kind, StdExportKind::Value);
    assert_eq!(console, export("std/process", "Console").unwrap());
    assert_eq!(console, module_exports("std/process").unwrap()[0]);
    assert!(console.has_value());
    assert!(!console.has_type());
    assert!(!console.constructible);
    assert!(!is_constructor("Console"));
}
