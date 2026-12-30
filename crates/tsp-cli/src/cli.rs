//! Command-line arguments and dispatch.

use crate::commands::{build_file, check_file, ir_file, lex_file, parse_file};
use crate::package::{
    add_command, build_package_mode, check_package_mode, init_command, install_command,
    remove_command, run_package_mode,
};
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
                        .required(false)
                        .help("Path to the source file (defaults to the nearest package)"),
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
                    "Compile a TSP source file or package to JavaScript, C11 source, or a native executable",
                )
                .arg(
                    Arg::new("file")
                        .required(false)
                        .help("Path to the source file (defaults to the nearest package)"),
                )
                .arg(
                    Arg::new("target")
                        .long("target")
                        .value_name("TARGET")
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
                    "Compile a TSP source file or package binary and execute it with Node.js or as a native executable",
                )
                .arg(
                    Arg::new("file")
                        .required(false)
                        .help("Path to a source file, or a package binary name"),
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
        .subcommand(
            Command::new("init")
                .about("Create a tsp.json manifest in the current directory")
                .arg(
                    Arg::new("name")
                        .long("name")
                        .value_name("PACKAGE")
                        .help("Package name in @scope/name form"),
                )
                .arg(
                    Arg::new("private")
                        .long("private")
                        .action(ArgAction::SetTrue)
                        .help("Mark the package as private"),
                )
                .arg(
                    Arg::new("workspace")
                        .long("workspace")
                        .action(ArgAction::SetTrue)
                        .help("Create a virtual workspace manifest"),
                )
                .arg(
                    Arg::new("force")
                        .long("force")
                        .action(ArgAction::SetTrue)
                        .help("Overwrite an existing tsp.json"),
                ),
        )
        .subcommand(Command::new("install").about("Resolve dependencies and write tsp.lock"))
        .subcommand(
            Command::new("add")
                .about("Add a dependency to the current package")
                .arg(
                    Arg::new("package")
                        .required(true)
                        .help("Package name, optionally followed by @version-requirement"),
                )
                .arg(
                    Arg::new("dev")
                        .long("dev")
                        .action(ArgAction::SetTrue)
                        .help("Add to devDependencies"),
                )
                .arg(
                    Arg::new("path")
                        .long("path")
                        .value_name("DIR")
                        .help("Add a path dependency"),
                )
                .arg(
                    Arg::new("workspace")
                        .long("workspace")
                        .action(ArgAction::SetTrue)
                        .help("Add a workspace dependency"),
                )
                .arg(
                    Arg::new("git")
                        .long("git")
                        .value_name("URL")
                        .help("Add a Git dependency"),
                )
                .arg(
                    Arg::new("rev")
                        .long("rev")
                        .value_name("REV")
                        .help("Git revision for --git"),
                ),
        )
        .subcommand(
            Command::new("remove")
                .about("Remove a dependency from the current package")
                .arg(
                    Arg::new("package")
                        .required(true)
                        .help("Package name to remove"),
                ),
        )
        .get_matches();

    let Some((command, sub)) = matches.subcommand() else {
        eprintln!("tsp: a subcommand is required");
        return ExitCode::FAILURE;
    };

    match command {
        "lex" => {
            let Some(file) = sub.get_one::<String>("file") else {
                eprintln!("tsp: the `lex` subcommand requires a source file");
                return ExitCode::FAILURE;
            };
            lex_file(Path::new(file))
        }
        "check" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            match sub.get_one::<String>("file") {
                Some(file) => check_file(Path::new(file), target, sub.get_flag("json")),
                None => check_package_mode(target, sub.get_flag("json")),
            }
        }
        "ir" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let Some(file) = sub.get_one::<String>("file") else {
                eprintln!("tsp: the `ir` subcommand requires a source file");
                return ExitCode::FAILURE;
            };
            ir_file(Path::new(file), target)
        }
        "parse" => {
            let Some(file) = sub.get_one::<String>("file") else {
                eprintln!("tsp: the `parse` subcommand requires a source file");
                return ExitCode::FAILURE;
            };
            parse_file(Path::new(file), sub.get_flag("debug-ast"))
        }
        "build" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let signal_guard = interrupts::SignalGuard::install();
            let mut native_options = native_options_from_args(sub);
            let file = sub.get_one::<String>("file");
            let requested_target = sub.get_one::<String>("target").map(String::as_str);
            if requested_target == Some("native") || file.is_none() {
                native_options.interrupt = signal_guard.flag();
            }
            let result = match file {
                Some(file) => build_file(
                    Path::new(file),
                    requested_target.unwrap_or("js"),
                    sub.get_one::<String>("output").map(String::as_str),
                    sub.get_flag("emit-c"),
                    sub.get_flag("force"),
                    native_options,
                    target,
                    signal_guard.flag(),
                ),
                None => build_package_mode(
                    requested_target,
                    sub.get_flag("emit-c"),
                    sub.get_flag("force"),
                    native_options,
                    target,
                    signal_guard.flag(),
                ),
            };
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
            let requested_target = sub
                .get_one::<String>("target")
                .map(String::as_str)
                .unwrap_or("js");
            let options = native_options_from_args(sub);
            match sub.get_one::<String>("file") {
                Some(path)
                    if path.ends_with(".tsp")
                        || path.ends_with(".d.tsp")
                        || Path::new(path).is_file() =>
                {
                    run_file(Path::new(path), requested_target, options, target)
                }
                other => {
                    run_package_mode(other.map(String::as_str), requested_target, options, target)
                }
            }
        }
        "init" => init_command(
            sub.get_one::<String>("name").map(String::as_str),
            sub.get_flag("private"),
            sub.get_flag("workspace"),
            sub.get_flag("force"),
        ),
        "install" => install_command(),
        "add" => add_command(
            sub.get_one::<String>("package")
                .map(String::as_str)
                .unwrap_or_default(),
            sub.get_flag("dev"),
            sub.get_one::<String>("path").map(String::as_str),
            sub.get_flag("workspace"),
            sub.get_one::<String>("git").map(String::as_str),
            sub.get_one::<String>("rev").map(String::as_str),
        ),
        "remove" => remove_command(
            sub.get_one::<String>("package")
                .map(String::as_str)
                .unwrap_or_default(),
        ),
        other => {
            eprintln!("tsp: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
    }
}

/// Native compilation flags shared by `build` and `run`.
fn native_compile_args() -> [Arg; 2] {
    [
        Arg::new("opt")
            .long("opt")
            .value_name("LEVEL")
            .default_value("0")
            .value_parser(clap::value_parser!(u8).range(0..=3))
            .help("Native optimization level (0-3)"),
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
        interrupt: None,
    }
}

/// Reports an error when native-only flags are combined with the JS target.
pub(crate) fn reject_native_flags_for_js(options: &NativeOptions) -> Result<(), ExitCode> {
    if options.opt_level > 0 || options.sanitize {
        eprintln!("error: --opt and --sanitize are only supported with --target native");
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
