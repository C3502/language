//! Stdio entry point for the `tsp-lsp` language server binary.

use std::path::PathBuf;

use tsp_lsp::stdlib;

fn main() {
    let stdlib_dir = resolve_stdlib_dir();
    if let Err(error) = tsp_lsp::run_stdio_with_stdlib_dir(stdlib_dir) {
        eprintln!("tsp-lsp: {error}");
        std::process::exit(1);
    }
}

/// Resolves the standard-library directory from arguments, environment, or
/// executable-relative defaults.
fn resolve_stdlib_dir() -> Option<PathBuf> {
    stdlib::parse_stdlib_dir_args(std::env::args().skip(1))
        .or_else(stdlib::env_stdlib_dir)
        .or_else(stdlib::detect_stdlib_dir)
}
