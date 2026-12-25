//! Thin Language Server Protocol implementation for TSP.
//!
//! Consumes the read-only [`tsp_sema::SemanticModel`] directly without
//! duplicating parsing, name resolution, or type checking logic.

pub mod handlers;
pub mod position;
pub mod protocol;
pub mod server;
pub mod stdlib;
pub mod workspace;

pub use server::LspServer;

use std::io::{self, BufReader, BufWriter};
use std::path::PathBuf;

/// Runs the language server over process stdin and stdout, auto-detecting a
/// local standard-library directory when one is available.
pub fn run_stdio() -> io::Result<()> {
    run_stdio_with_stdlib_dir(stdlib::detect_stdlib_dir())
}

/// Runs the language server over process stdin and stdout with an optional
/// local standard-library directory.
pub fn run_stdio_with_stdlib_dir(stdlib_dir: Option<PathBuf>) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());
    let mut server = LspServer::with_stdlib_dir(stdlib_dir);
    let clean = server.run(reader, writer)?;
    if !clean {
        std::process::exit(1);
    }
    Ok(())
}
