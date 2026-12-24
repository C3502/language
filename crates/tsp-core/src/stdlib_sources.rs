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
pub const STD_MATH: &str = include_str!("../../../stdlib/std/math.d.tsp");
pub const STD_TIME: &str = include_str!("../../../stdlib/std/time.d.tsp");
pub const STD_ENCODING: &str = include_str!("../../../stdlib/std/encoding.d.tsp");
pub const STD_AST: &str = include_str!("../../../stdlib/std/ast.d.tsp");
pub const STD_PROCESS: &str = include_str!("../../../stdlib/std/process.d.tsp");

pub const STDLIB_SOURCES: &[(&str, &str)] = &[
    ("std", STD_INDEX),
    ("std/types", STD_TYPES),
    ("std/operator", STD_OPERATOR),
    ("std/collections", STD_COLLECTIONS),
    ("std/async", STD_ASYNC),
    ("std/math", STD_MATH),
    ("std/time", STD_TIME),
    ("std/encoding", STD_ENCODING),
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
