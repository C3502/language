//! TSP command-line entry point.

mod cli;
mod commands;
mod diagnostics;
mod runner;

fn main() -> std::process::ExitCode {
    cli::run()
}
