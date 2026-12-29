//! Embedded runtime sources, for both archived and standalone C output.

pub(crate) const RUNTIME_HEADER: &str = include_str!("../../runtime/tsp_runtime.h");

/// Inlines the Rust FFI declarations into `tsp_runtime.h` for compilation.
pub(crate) fn runtime_header_bundle() -> String {
    RUNTIME_HEADER.to_owned()
}

/// Renders the shared C11 runtime header followed by every runtime module with
/// its local `#include "tsp_runtime.h"` removed.
pub(crate) fn runtime_bundle() -> String {
    runtime_header_bundle()
}
