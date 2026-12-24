//! Resolver support: std 类型/导出名称映射和 linked export 类型规范化。

use super::*;

pub(super) fn standard_type_utility_name(name: &str) -> Option<&'static str> {
    let export = stdlib::export_by_name(name).or_else(|| std_export_for_canonical(name))?;
    matches!(
        export.name,
        "Awaited" | "AwaitedError" | "Constructor" | "InstanceType" | "ConstructorParameters"
    )
    .then_some(export.name)
}

pub(super) fn std_export_for_canonical(canonical: &str) -> Option<stdlib::StdExport> {
    let (module, name) = canonical.split_once("::")?;
    let specifier = module.strip_prefix("<std:")?.strip_suffix('>')?;
    stdlib::export(specifier, name)
}

pub(super) fn std_operator_protocol(canonical: &str) -> Option<&'static str> {
    let name = canonical.strip_prefix("<std:std/operator>::")?;
    crate::operator::OperatorProtocol::from_name(name).map(crate::operator::OperatorProtocol::name)
}

pub(super) fn is_std_ast_node(canonical: &str) -> bool {
    canonical
        .strip_prefix("<std:std/ast>::")
        .is_some_and(stdlib::is_ast_node_type_name)
}

pub(super) fn std_export_name(name: &str) -> Option<&'static str> {
    std_export_for_canonical(name)
        .or_else(|| stdlib::export_by_name(name))
        .map(|export| export.name)
}

pub(super) fn std_declaration_origin(name: &str) -> Option<String> {
    let export = std_export_for_canonical(name).or_else(|| stdlib::export_by_name(name))?;
    let specifier = std_export_specifier(export.name)?;
    Some(format!("<std:{specifier}>::{}", export.name))
}

pub(super) fn internal_std_type_name(canonical: &str) -> Option<&'static str> {
    let export =
        std_export_for_canonical(canonical).or_else(|| stdlib::export_by_name(canonical))?;
    let specifier = std_export_specifier(export.name)?;
    match (specifier, export.name) {
        ("std/collections", "Array" | "ReadonlyArray")
        | ("std/async", "Promise")
        | ("std/types", "Optional" | "Nullable" | "Nullish" | "Awaitable")
        | ("std", "Union" | "Intersection") => Some(export.name),
        _ => None,
    }
}

pub(super) fn std_export_specifier(name: &str) -> Option<&'static str> {
    [
        "std",
        "std/types",
        "std/operator",
        "std/collections",
        "std/async",
        "std/math",
        "std/time",
        "std/encoding",
        "std/ast",
        "std/process",
    ]
    .into_iter()
    .find(|specifier| stdlib::export(specifier, name).is_some())
}

pub(super) fn linked_export_type_canonical(module: &LinkedModule, name: &str) -> Option<String> {
    linked_type_canonical(&module.exports, name)
}

pub(super) fn linked_type_canonical(
    exports: &std::collections::BTreeMap<String, LinkedExport>,
    name: &str,
) -> Option<String> {
    let mut segments = name.split('.');
    let first = segments.next()?;
    let mut export = exports.get(first)?;
    for segment in segments {
        export = export.namespace.as_ref()?.members.get(segment)?;
    }
    export
        .ty
        .as_ref()
        .and_then(LinkedType::canonical)
        .map(str::to_owned)
}

pub(super) fn linked_std_declaration_export(
    module: &LinkedModule,
    export: &stdlib::StdExport,
) -> Option<LinkedExport> {
    let mut declaration = module.exports.get(export.name)?.clone();
    if !export.has_type() {
        declaration.ty = None;
    }
    if !export.has_value() {
        declaration.value = None;
    }
    Some(declaration)
}

pub(super) fn retain_linked_export_types(export: &mut LinkedExport) {
    export.value = None;
    if let Some(LinkedType::Namespace(namespace)) = &mut export.ty {
        retain_linked_namespace_types(namespace);
    }
    if let Some(namespace) = &mut export.namespace {
        retain_linked_namespace_types(namespace);
    }
}

pub(super) fn retain_linked_namespace_types(namespace: &mut LinkedNamespace) {
    for export in namespace.members.values_mut() {
        retain_linked_export_types(export);
    }
    namespace.members.retain(|_, export| export.ty.is_some());
}
