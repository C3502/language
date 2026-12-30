//! TSP command-line entry point.

mod cli;
mod commands;
mod diagnostics;
mod package;
mod runner;

fn main() -> std::process::ExitCode {
    cli::run()
}
