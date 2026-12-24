//! Standard library: 导出表和查询 API.

use super::*;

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
    StdExport::type_only_with_arity("ReadonlyArray", 1, 1),
    StdExport::generic_class("Map", 2, 2),
    StdExport::type_only_with_arity("ReadonlyMap", 2, 2),
    StdExport::generic_class("Set", 1, 1),
    StdExport::type_only_with_arity("ReadonlySet", 1, 1),
    StdExport::type_only_with_arity("ReadonlySetLike", 1, 1),
    StdExport::type_and_value_with_arity("Iterator", 1, 3),
    StdExport::type_only_with_arity("Iterable", 1, 3),
    StdExport::type_only_with_arity("Generator", 1, 3),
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
    StdExport::enumeration("SettleMode", 0, 0, SETTLE_MODE_MEMBERS),
    StdExport::class("AbortController"),
    StdExport::type_and_value("AbortSignal"),
    StdExport::type_and_value("Timer"),
];

const MATH_EXPORTS: &[StdExport] = &[
    StdExport::value("getEulerNumber"),
    StdExport::value("getPi"),
    StdExport::value("getNaturalLogarithmOf2"),
    StdExport::value("getNaturalLogarithmOf10"),
    StdExport::value("getLogarithm2OfE"),
    StdExport::value("getLogarithm10OfE"),
    StdExport::value("getSquareRootOf2"),
    StdExport::value("getSquareRootOfHalf"),
    StdExport::value("absolute"),
    StdExport::value("sign"),
    StdExport::value("minimum"),
    StdExport::value("maximum"),
    StdExport::value("clamp"),
    StdExport::value("ceiling"),
    StdExport::value("floor"),
    StdExport::value("round"),
    StdExport::value("truncate"),
    StdExport::value("power"),
    StdExport::value("squareRoot"),
    StdExport::value("cubeRoot"),
    StdExport::value("hypotenuse"),
    StdExport::value("sumPrecise"),
    StdExport::value("exponential"),
    StdExport::value("exponentialMinusOne"),
    StdExport::value("naturalLogarithm"),
    StdExport::value("naturalLogarithmOnePlus"),
    StdExport::value("logarithm2"),
    StdExport::value("logarithm10"),
    StdExport::value("sine"),
    StdExport::value("cosine"),
    StdExport::value("tangent"),
    StdExport::value("arcSine"),
    StdExport::value("arcCosine"),
    StdExport::value("arcTangent"),
    StdExport::value("arcTangent2"),
    StdExport::value("hyperbolicSine"),
    StdExport::value("hyperbolicCosine"),
    StdExport::value("hyperbolicTangent"),
    StdExport::value("inverseHyperbolicSine"),
    StdExport::value("inverseHyperbolicCosine"),
    StdExport::value("inverseHyperbolicTangent"),
    StdExport::value("random"),
];

const TIME_EXPORTS: &[StdExport] = &[
    StdExport::type_and_value("Date"),
    StdExport::enumeration("Month", 0, 0, MONTH_MEMBERS),
    StdExport::enumeration("Weekday", 0, 0, WEEKDAY_MEMBERS),
];

const ENCODING_EXPORTS: &[StdExport] = &[
    StdExport::enumeration("JsonValue", 0, 0, JSON_VALUE_MEMBERS),
    StdExport::namespace("Json"),
    StdExport::namespace("Base64"),
    StdExport::enumeration_with_namespace("TextEncoding", 0, 0, TEXT_ENCODING_MEMBERS),
];

const PROCESS_EXPORTS: &[StdExport] = &[
    StdExport::namespace("Console"),
    StdExport::type_and_value("Process"),
];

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
        "std/math" => Some(MATH_EXPORTS),
        "std/time" => Some(TIME_EXPORTS),
        "std/encoding" => Some(ENCODING_EXPORTS),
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
        MATH_EXPORTS,
        TIME_EXPORTS,
        ENCODING_EXPORTS,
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
        MATH_EXPORTS,
        TIME_EXPORTS,
        ENCODING_EXPORTS,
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
