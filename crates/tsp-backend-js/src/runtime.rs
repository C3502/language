//! Embedded JavaScript runtime helpers emitted at the top of every program.
//!
//! The runtime owns checked 64-bit integer arithmetic, trap propagation,
//! operator protocols, stable method binding, runtime type checks, enum
//! values, and a compact standard-library surface (`__tsp_std`).
//!
//! The emitted code is assembled from focused, syntax-highlighted sections
//! under `crates/tsp-backend-js/runtime/` in dependency order.

/// Self-contained ESM runtime code emitted before user declarations.
pub(crate) const RUNTIME_JS: &str = concat!(
    include_str!("../runtime/core.js"),
    include_str!("../runtime/primitives.js"),
    include_str!("../runtime/hashing.js"),
    include_str!("../runtime/collections.js"),
    include_str!("../runtime/ordering.js"),
    include_str!("../runtime/enums.js"),
    include_str!("../runtime/members.js"),
    include_str!("../runtime/iterators.js"),
    include_str!("../runtime/primitive-members.js"),
    include_str!("../runtime/collection-members.js"),
    include_str!("../runtime/classes.js"),
    include_str!("../runtime/std.js"),
    include_str!("../runtime/std-date.js"),
    include_str!("../runtime/std-json.js"),
    include_str!("../runtime/std-encoding.js"),
    include_str!("../runtime/std-process.js"),
    include_str!("../runtime/std-timers.js"),
    include_str!("../runtime/std-namespaces.js"),
);

#[cfg(test)]
mod tests {
    use super::RUNTIME_JS;

    #[test]
    fn runtime_is_non_empty_and_balanced() {
        assert!(RUNTIME_JS.starts_with("// ===== TSP runtime ====="));
        assert!(RUNTIME_JS.contains("function __tsp_str("));
        assert!(RUNTIME_JS.contains("const __tsp_std = {"));
        assert!(RUNTIME_JS.trim_end().ends_with("]);"));
    }
}
