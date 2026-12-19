//! Embedded v0.1.62 standard library declaration files.
//!
//! These are resource files for tooling and language servers. The frontend's
//! canonical import tables remain in [`crate::stdlib`].

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const STD_INDEX: &str = include_str!("../../../stdlib/std/index.d.tsp");
pub const STD_TYPES: &str = include_str!("../../../stdlib/std/types.d.tsp");
pub const STD_OPERATOR: &str = include_str!("../../../stdlib/std/operator.d.tsp");
pub const STD_COLLECTIONS: &str = include_str!("../../../stdlib/std/collections.d.tsp");
pub const STD_ASYNC: &str = include_str!("../../../stdlib/std/async.d.tsp");
pub const STD_BINARY: &str = include_str!("../../../stdlib/std/binary.d.tsp");
pub const STD_UTILS: &str = include_str!("../../../stdlib/std/utils.d.tsp");
pub const STD_AST: &str = include_str!("../../../stdlib/std/ast.d.tsp");
pub const STD_PROCESS: &str = include_str!("../../../stdlib/std/process.d.tsp");

pub const STDLIB_SOURCES: &[(&str, &str)] = &[
    ("std", STD_INDEX),
    ("std/types", STD_TYPES),
    ("std/operator", STD_OPERATOR),
    ("std/collections", STD_COLLECTIONS),
    ("std/async", STD_ASYNC),
    ("std/binary", STD_BINARY),
    ("std/utils", STD_UTILS),
    ("std/ast", STD_AST),
    ("std/process", STD_PROCESS),
];

pub fn source(specifier: &str) -> Option<&'static str> {
    STDLIB_SOURCES
        .iter()
        .find_map(|(candidate, source)| (*candidate == specifier).then_some(*source))
}

pub fn sources() -> impl Iterator<Item = (&'static str, &'static str)> {
    STDLIB_SOURCES.iter().copied()
}
