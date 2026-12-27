//! Command-line arguments and dispatch.

use crate::commands::{build_file, check_file, ir_file, lex_file, parse_file};
use crate::runner::{interrupts, run_file};
use clap::{Arg, ArgAction, Command};
use std::{path::Path, process::ExitCode};
use tsp_backend_c::NativeOptions;

pub(crate) fn run() -> ExitCode {
    let matches = Command::new("tsp")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Compiler toolchain for the TSP language")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("lex").about("Tokenize a TSP source file").arg(
                Arg::new("file")
                    .required(true)
                    .help("Path to the source file"),
            ),
        )
        .subcommand(with_target_args(
            Command::new("check")
                .about(
                    "Run lexing, parsing, semantic checks, and Core IR lowering for a TSP file",
                )
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(ArgAction::SetTrue)
                        .help("Print structured JSON diagnostics to standard output"),
                ),
        ))
        .subcommand(with_target_args(
            Command::new("ir")
                .about("Lower a TSP file to desugared Core IR and print the readable dump")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                ),
        ))
        .subcommand(
            Command::new("parse")
                .about("Parse a TSP source file")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                )
                .arg(
                    Arg::new("debug-ast")
                        .long("debug-ast")
                        .action(ArgAction::SetTrue)
                        .help("Print the full parsed AST using Debug formatting"),
                ),
        )
        .subcommand(with_target_args(
            Command::new("build")
                .about(
                    "Compile a TSP source file to JavaScript, C11 source, or a native executable",
                )
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                )
                .arg(
                    Arg::new("target")
                        .long("target")
                        .value_name("TARGET")
                        .default_value("js")
                        .help("Output target: \"js\" or \"native\""),
                )
                .arg(
                    Arg::new("output")
                        .short('o')
                        .long("output")
                        .value_name("FILE")
                        .help(
                            "Write generated JavaScript/C11 to FILE or the native binary to FILE",
                        ),
                )
                .arg(
                    Arg::new("emit-c")
                        .long("emit-c")
                        .action(ArgAction::SetTrue)
                        .help("With --target native, emit readable C11 source instead of a binary"),
                )
                .arg(
                    Arg::new("force")
                        .long("force")
                        .action(ArgAction::SetTrue)
                        .help("Overwrite the default native output binary when it already exists"),
                )
                .args(native_compile_args()),
        ))
        .subcommand(with_target_args(
            Command::new("run")
                .about(
                    "Compile a TSP source file and execute it with Node.js or as a native executable",
                )
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                )
                .arg(
                    Arg::new("target")
                        .long("target")
                        .value_name("TARGET")
                        .default_value("js")
                        .help("Execution target: \"js\" or \"native\""),
                )
                .args(native_compile_args()),
        ))
        .get_matches();

    let Some((command, sub)) = matches.subcommand() else {
        eprintln!("tsp: a subcommand is required");
        return ExitCode::FAILURE;
    };
    let Some(file) = sub.get_one::<String>("file") else {
        eprintln!("tsp: the `{command}` subcommand requires a source file");
        return ExitCode::FAILURE;
    };

    match command {
        "lex" => lex_file(Path::new(file)),
        "check" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            check_file(Path::new(file), target, sub.get_flag("json"))
        }
        "ir" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            ir_file(Path::new(file), target)
        }
        "parse" => parse_file(Path::new(file), sub.get_flag("debug-ast")),
        "build" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let signal_guard = interrupts::SignalGuard::install();
            let mut native_options = native_options_from_args(sub);
            if sub
                .get_one::<String>("target")
                .map(String::as_str)
                .unwrap_or("js")
                == "native"
            {
                native_options.interrupt = signal_guard.flag();
            }
            let result = build_file(
                Path::new(file),
                sub.get_one::<String>("target")
                    .map(String::as_str)
                    .unwrap_or("js"),
                sub.get_one::<String>("output").map(String::as_str),
                sub.get_flag("emit-c"),
                sub.get_flag("force"),
                native_options,
                target,
                signal_guard.flag(),
            );
            if signal_guard.pending().is_some() {
                ExitCode::from(130)
            } else {
                result
            }
        }
        "run" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            run_file(
                Path::new(file),
                sub.get_one::<String>("target")
                    .map(String::as_str)
                    .unwrap_or("js"),
                native_options_from_args(sub),
                target,
            )
        }
        other => {
            eprintln!("tsp: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Native compilation flags shared by `build` and `run`.
fn native_compile_args() -> [Arg; 3] {
    [
        Arg::new("opt")
            .long("opt")
            .value_name("LEVEL")
            .default_value("0")
            .value_parser(clap::value_parser!(u8).range(0..=3))
            .help("Native optimization level (0-3)"),
        Arg::new("boehm-gc")
            .long("boehm-gc")
            .action(ArgAction::SetTrue)
            .help("Force Boehm GC support when compiling for the native target"),
        Arg::new("sanitize")
            .long("sanitize")
            .action(ArgAction::SetTrue)
            .help("Enable AddressSanitizer and UndefinedBehaviorSanitizer for native builds"),
    ]
}

/// Builds [`NativeOptions`] from shared native compilation flags.
fn native_options_from_args(sub: &clap::ArgMatches) -> NativeOptions {
    NativeOptions {
        opt_level: *sub.get_one::<u8>("opt").unwrap_or(&0),
        sanitize: sub.get_flag("sanitize"),
        use_boehm_gc: if sub.get_flag("boehm-gc") {
            Some(true)
        } else {
            None
        },
        interrupt: None,
    }
}

/// Reports an error when native-only flags are combined with the JS target.
pub(crate) fn reject_native_flags_for_js(options: &NativeOptions) -> Result<(), ExitCode> {
    if options.opt_level > 0 || options.sanitize || options.use_boehm_gc.is_some() {
        eprintln!(
            "error: --opt, --sanitize, and --boehm-gc are only supported with --target native"
        );
        return Err(ExitCode::FAILURE);
    }
    Ok(())
}

/// Adds `--platform` and `--arch` options shared by code-producing commands.
fn with_target_args(command: Command) -> Command {
    command
        .arg(
            Arg::new("platform")
                .long("platform")
                .value_name("NAME")
                .help("Target platform for conditional compilation (default: host)"),
        )
        .arg(
            Arg::new("arch")
                .long("arch")
                .value_name("NAME")
                .help("Target architecture for conditional compilation (default: host)"),
        )
}

/// Resolves `--platform` / `--arch` into a [`CompilationTarget`].
fn resolve_target(sub: &clap::ArgMatches) -> Result<tsp_sema::CompilationTarget, ExitCode> {
    let platform = sub.get_one::<String>("platform").map(String::as_str);
    let architecture = sub.get_one::<String>("arch").map(String::as_str);
    tsp_sema::target_from_cli(platform, architecture).map_err(|message| {
        eprintln!("error: {message}");
        ExitCode::FAILURE
    })
}
