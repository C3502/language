use std::process::ExitCode;

fn main() -> ExitCode {
    configure_environment();
    match tsp_lsp::run_stdio() {
        Ok(code) => ExitCode::from(code as u8),
        Err(error) => {
            eprintln!("tsp-lsp: {error}");
            ExitCode::FAILURE
        }
    }
}

fn configure_environment() {
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--stdlib-dir" {
            if let Some(directory) = arguments.next() {
                std::env::set_var("TSP_STDLIB_DIR", directory);
            }
        } else if let Some(directory) = argument.to_string_lossy().strip_prefix("--stdlib-dir=") {
            std::env::set_var("TSP_STDLIB_DIR", directory);
        }
    }
}
