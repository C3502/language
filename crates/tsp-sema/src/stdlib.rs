//! Embedded standard-library declarations and module specifier mapping.
//!
//! The repository's `stdlib/std/*.d.tsp` files are the single source of truth
//! for standard-library declarations. This module embeds them with
//! `include_str!` and maps public specifiers (`std`, `std/types`, ...) to
//! virtual paths. Parsing and dependency loading use the regular
//! `tsp_syntax::parse` + module graph pipeline; no symbols are hardcoded here.

/// Names exported by `std` and injected into the implicit Prelude scope.
pub const PRELUDE_NAMES: &[&str] = &["Int", "Float", "String", "Boolean", "Object", "RegExp"];

/// Every standard-library module specifier, in deterministic order.
pub const ALL_STD_SPECIFIERS: &[&str] = &[
    "std",
    "std/types",
    "std/operator",
    "std/collections",
    "std/async",
    "std/math",
    "std/time",
    "std/encoding",
    "std/process",
    "std/ast",
];

/// `(specifier, virtual path, source text)` for each embedded declaration file.
const STD_MODULES: &[(&str, &str, &str)] = &[
    (
        "std",
        "std/index.d.tsp",
        include_str!("../../../stdlib/std/index.d.tsp"),
    ),
    (
        "std/types",
        "std/types.d.tsp",
        include_str!("../../../stdlib/std/types.d.tsp"),
    ),
    (
        "std/operator",
        "std/operator.d.tsp",
        include_str!("../../../stdlib/std/operator.d.tsp"),
    ),
    (
        "std/collections",
        "std/collections.d.tsp",
        include_str!("../../../stdlib/std/collections.d.tsp"),
    ),
    (
        "std/async",
        "std/async.d.tsp",
        include_str!("../../../stdlib/std/async.d.tsp"),
    ),
    (
        "std/math",
        "std/math.d.tsp",
        include_str!("../../../stdlib/std/math.d.tsp"),
    ),
    (
        "std/time",
        "std/time.d.tsp",
        include_str!("../../../stdlib/std/time.d.tsp"),
    ),
    (
        "std/encoding",
        "std/encoding.d.tsp",
        include_str!("../../../stdlib/std/encoding.d.tsp"),
    ),
    (
        "std/process",
        "std/process.d.tsp",
        include_str!("../../../stdlib/std/process.d.tsp"),
    ),
    (
        "std/ast",
        "std/ast.d.tsp",
        include_str!("../../../stdlib/std/ast.d.tsp"),
    ),
];

/// Returns whether `specifier` names the standard library or a submodule.
pub fn is_std_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

/// Looks up an embedded standard-library module by specifier.
///
/// Returns its virtual path (for example `std/types.d.tsp`) and source text.
pub fn std_source(specifier: &str) -> Option<(&'static str, &'static str)> {
    STD_MODULES
        .iter()
        .find(|(name, _, _)| *name == specifier)
        .map(|(_, path, source)| (*path, *source))
}

/// Returns every standard-library module specifier.
pub fn all_std_specifiers() -> &'static [&'static str] {
    ALL_STD_SPECIFIERS
}
