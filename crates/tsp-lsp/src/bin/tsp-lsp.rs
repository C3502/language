use std::process::ExitCode;

fn main() -> ExitCode {
    match tsp_lsp::run_stdio() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tsp-lsp: {error}");
            ExitCode::FAILURE
        }
    }
}
