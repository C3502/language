//! Embedded v0.1.57 standard library source files.
//!
//! These are resource files for tooling and language servers. The frontend's
//! canonical import tables remain in [`crate::stdlib`].

pub const VERSION: &str = "0.1.57";

pub const STD_INDEX: &str = include_str!("../../../stdlib/std/index.tsp");
pub const STD_COLLECTIONS: &str = include_str!("../../../stdlib/std/collections.tsp");
pub const STD_ASYNC: &str = include_str!("../../../stdlib/std/async.tsp");
pub const STD_BINARY: &str = include_str!("../../../stdlib/std/binary.tsp");
pub const STD_UTILS: &str = include_str!("../../../stdlib/std/utils.tsp");
pub const STD_AST: &str = include_str!("../../../stdlib/std/ast.tsp");

pub const STDLIB_SOURCES: &[(&str, &str)] = &[
    ("std", STD_INDEX),
    ("std/collections", STD_COLLECTIONS),
    ("std/async", STD_ASYNC),
    ("std/binary", STD_BINARY),
    ("std/utils", STD_UTILS),
    ("std/ast", STD_AST),
];

pub fn source(specifier: &str) -> Option<&'static str> {
    STDLIB_SOURCES
        .iter()
        .find_map(|(candidate, source)| (*candidate == specifier).then_some(*source))
}

pub fn sources() -> impl Iterator<Item = (&'static str, &'static str)> {
    STDLIB_SOURCES.iter().copied()
}
