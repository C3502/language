use clap::{Arg, Command as ClapCommand};
use std::ffi::OsString;
use std::fs;
use std::process::ExitCode;
use tsp::{parse, resolve_source, Diagnostic};

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliCommand {
    Parse(String),
    Resolve(String),
    Lsp,
}

fn main() -> ExitCode {
    let command = match parse_arguments(std::env::args_os()) {
        Ok(command) => command,
        Err(error) => error.exit(),
    };

    match command {
        CliCommand::Parse(path) => run_parse(&path),
        CliCommand::Resolve(path) => run_resolve(&path),
        CliCommand::Lsp => run_lsp(),
    }
}

fn parse_arguments<I, T>(arguments: I) -> Result<CliCommand, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let matches = cli().try_get_matches_from(arguments)?;
    match matches.subcommand() {
        Some(("parse", matches)) => Ok(CliCommand::Parse(
            matches
                .get_one::<String>("source-file")
                .expect("clap requires the source-file argument")
                .clone(),
        )),
        Some(("resolve", matches)) => Ok(CliCommand::Resolve(
            matches
                .get_one::<String>("source-file")
                .expect("clap requires the source-file argument")
                .clone(),
        )),
        Some(("lsp", _)) => Ok(CliCommand::Lsp),
        _ => unreachable!("clap requires a known subcommand"),
    }
}

fn cli() -> ClapCommand {
    ClapCommand::new("tsp")
        .about("TSP language frontend and language server")
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            ClapCommand::new("parse")
                .about("Parse a TSP source file and print its AST")
                .arg(source_file_argument()),
        )
        .subcommand(
            ClapCommand::new("resolve")
                .about("Parse a TSP source file and run name resolution")
                .arg(source_file_argument()),
        )
        .subcommand(ClapCommand::new("lsp").about("Run the TSP language server over stdio"))
}

fn source_file_argument() -> Arg {
    Arg::new("source-file")
        .help("TSP source file to process")
        .required(true)
        .value_name("source-file")
}

fn run_parse(path: &str) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(exit_code) => return exit_code,
    };

    match parse(&source) {
        Ok(source_file) => {
            println!("{source_file:#?}");
            ExitCode::SUCCESS
        }
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                print_diagnostic(path, &source, &diagnostic);
            }
            ExitCode::FAILURE
        }
    }
}

fn run_resolve(path: &str) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(exit_code) => return exit_code,
    };

    match resolve_source(&source) {
        Ok(_) => {
            println!("name resolution passed");
            ExitCode::SUCCESS
        }
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                print_diagnostic(path, &source, &diagnostic);
            }
            ExitCode::FAILURE
        }
    }
}

fn run_lsp() -> ExitCode {
    match tsp_lsp::run_stdio() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: language server failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn read_source(path: &str) -> Result<String, ExitCode> {
    fs::read_to_string(path).map_err(|error| {
        eprintln!("error: could not read `{path}`: {error}");
        ExitCode::FAILURE
    })
}

fn print_diagnostic(path: &str, source: &str, diagnostic: &Diagnostic) {
    let (line, column) = diagnostic.line_column(source);
    eprintln!("{path}:{line}:{column}: error: {}", diagnostic.message);

    if let Some(line_text) = source.lines().nth(line.saturating_sub(1)) {
        eprintln!("{line_text}");
        eprintln!("{}^", " ".repeat(column.saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_arguments, CliCommand};

    #[test]
    fn parses_file_subcommands() {
        assert_eq!(
            parse_arguments(["tsp", "parse", "input.tsp"]).unwrap(),
            CliCommand::Parse("input.tsp".to_owned())
        );
        assert_eq!(
            parse_arguments(["tsp", "resolve", "input.tsp"]).unwrap(),
            CliCommand::Resolve("input.tsp".to_owned())
        );
    }

    #[test]
    fn parses_lsp_subcommand() {
        assert_eq!(parse_arguments(["tsp", "lsp"]).unwrap(), CliCommand::Lsp);
    }

    #[test]
    fn requires_source_file() {
        assert!(parse_arguments(["tsp", "parse"]).is_err());
    }
}
