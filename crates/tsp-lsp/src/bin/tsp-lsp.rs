//! Stdio entry point for the `tsp-lsp` language server binary.

fn main() {
    skip_stdlib_dir_argument();
    if let Err(error) = tsp_lsp::run_stdio() {
        eprintln!("tsp-lsp: {error}");
        std::process::exit(1);
    }
}

/// Accepts `--stdlib-dir <path>` for compatibility with existing launchers.
///
/// The standard library is embedded in `tsp-sema`, so the value is ignored.
fn skip_stdlib_dir_argument() {
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        if argument == "--stdlib-dir" {
            let _ = args.next();
        }
    }
}
