//! Thin Language Server Protocol implementation for TSP.
//!
//! Consumes the read-only [`tsp_sema::SemanticModel`] directly without
//! duplicating parsing, name resolution, or type checking logic.

pub mod handlers;
pub mod position;
pub mod protocol;
pub mod server;
pub mod workspace;

pub use server::LspServer;

use std::io::{self, BufReader, BufWriter};

/// Runs the language server over process stdin and stdout.
pub fn run_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());
    let mut server = LspServer::new();
    let clean = server.run(reader, writer)?;
    if !clean {
        std::process::exit(1);
    }
    Ok(())
}
