//! Embedded ESM runtime, assembled from the sections selected by Core IR.

use crate::emit::features::RuntimeFeatures;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Section {
    Hashing,
    Collections,
    Ordering,
    Enums,
    Iterators,
    PrimitiveMembers,
    CollectionMembers,
    Classes,
    Console,
    Namespaces,
    Arrays,
    IteratorNamespace,
    RegExp,
    Promise,
    Math,
    Date,
    Json,
    Encoding,
    Process,
    Timers,
}

/// Initialization order matters for sections that create namespaces or enums.
pub(crate) const SECTIONS: &[(Section, &str)] = &[
    (Section::Hashing, include_str!("../runtime/hashing.js")),
    (Section::Ordering, include_str!("../runtime/ordering.js")),
    (Section::Enums, include_str!("../runtime/enums.js")),
    (Section::Iterators, include_str!("../runtime/iterators.js")),
    (
        Section::PrimitiveMembers,
        include_str!("../runtime/primitive-members.js"),
    ),
    (
        Section::CollectionMembers,
        include_str!("../runtime/collection-members.js"),
    ),
    (
        Section::Collections,
        include_str!("../runtime/collections.js"),
    ),
    (Section::Classes, include_str!("../runtime/classes.js")),
    (Section::Console, include_str!("../runtime/std.js")),
    (
        Section::Namespaces,
        include_str!("../runtime/std-namespaces.js"),
    ),
    (Section::Arrays, include_str!("../runtime/std-arrays.js")),
    (
        Section::IteratorNamespace,
        include_str!("../runtime/std-iterators.js"),
    ),
    (Section::RegExp, include_str!("../runtime/std-regexp.js")),
    (Section::Promise, include_str!("../runtime/std-promise.js")),
    (Section::Math, include_str!("../runtime/std-math.js")),
    (Section::Date, include_str!("../runtime/std-date.js")),
    (Section::Json, include_str!("../runtime/std-json.js")),
    (
        Section::Encoding,
        include_str!("../runtime/std-encoding.js"),
    ),
    (Section::Process, include_str!("../runtime/std-process.js")),
    (Section::Timers, include_str!("../runtime/std-timers.js")),
];

pub(crate) fn emit_runtime(out: &mut String, features: &RuntimeFeatures) {
    out.push_str(concat!(
        include_str!("../runtime/core.js"),
        include_str!("../runtime/primitives.js"),
        include_str!("../runtime/members.js"),
    ));
    for &(section, source) in SECTIONS {
        if features.contains(section) {
            out.push_str(source);
        }
    }
}
