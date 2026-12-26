//! TSP command-line entry point.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Arg, ArgAction, Command};
use tsp_backend_c::NativeOptions;
use tsp_diagnostics::{render_all, SourceMap};

fn main() -> ExitCode {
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
            build_file(
                Path::new(file),
                sub.get_one::<String>("target")
                    .map(String::as_str)
                    .unwrap_or("js"),
                sub.get_one::<String>("output").map(String::as_str),
                sub.get_flag("emit-c"),
                sub.get_flag("force"),
                native_options_from_args(sub),
                target,
            )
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
    }
}

/// Reports an error when native-only flags are combined with the JS target.
fn reject_native_flags_for_js(options: &NativeOptions) -> Result<(), ExitCode> {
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

/// Tokenizes `path` and prints one line per token, or rendered diagnostics.
fn lex_file(path: &Path) -> ExitCode {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let mut sources = SourceMap::new();
    let source = sources.add_file(path.display().to_string(), text);
    let tsp_syntax::LexResult {
        tokens,
        diagnostics,
    } = tsp_syntax::lex(source, sources.get(source).text());

    if diagnostics.has_errors() {
        eprintln!("{}", render_all(&diagnostics.into_vec(), &sources));
        return ExitCode::FAILURE;
    }

    let file = sources.get(source);
    for token in tokens {
        let position = file.line_col(token.span.start);
        println!(
            "{}:{}  {}  {:?}",
            position.line,
            position.column,
            token.kind,
            file.slice(token.span)
        );
    }
    ExitCode::SUCCESS
}

/// Parses `path`, printing diagnostics on failure or a concise AST summary.
fn parse_file(path: &Path, debug_ast: bool) -> ExitCode {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let mut sources = SourceMap::new();
    let source = sources.add_file(path.display().to_string(), text);
    let source_text = sources.get(source).text();
    let result = if path.to_string_lossy().ends_with(".d.tsp") {
        tsp_syntax::parse_declaration(source, source_text)
    } else {
        tsp_syntax::parse(source, source_text)
    };

    if !result.diagnostics.is_empty() {
        eprintln!("{}", render_all(&result.diagnostics.into_vec(), &sources));
        return ExitCode::FAILURE;
    }

    println!(
        "parsed {}: {} top-level item(s)",
        path.display(),
        result.file.items.len()
    );
    for item in &result.file.items {
        println!("  - {}", describe_module_item(item));
    }
    if debug_ast {
        println!("{:#?}", result.file);
    }
    ExitCode::SUCCESS
}

fn report_read_error(path: &Path, error: &std::io::Error, json: bool) -> ExitCode {
    if json {
        let payload = serde_json::json!({
            "file": path.display().to_string(),
            "success": false,
            "error": error.to_string(),
            "errorCount": 0,
            "warningCount": 0,
            "diagnostics": [],
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
        );
    } else {
        eprintln!("error: failed to read {}: {error}", path.display());
    }
    ExitCode::FAILURE
}

/// Serializes one diagnostic into the JSON shape emitted by `tsp check --json`.
fn diagnostic_json(
    diagnostic: &tsp_diagnostics::Diagnostic,
    sources: &SourceMap,
) -> serde_json::Value {
    use serde_json::{json, Value};
    let labels: Vec<Value> = diagnostic
        .labels
        .iter()
        .map(|label| {
            let location = sources.try_get(label.span.source).map(|file| {
                let start = file.line_col(label.span.start);
                let end = file.line_col(label.span.end);
                (
                    file.path().to_string(),
                    start.line,
                    start.column,
                    end.line,
                    end.column,
                )
            });
            match location {
                Some((path, line, column, end_line, end_column)) => json!({
                    "primary": label.is_primary,
                    "message": label.message,
                    "file": path,
                    "line": line,
                    "column": column,
                    "endLine": end_line,
                    "endColumn": end_column,
                }),
                None => json!({
                    "primary": label.is_primary,
                    "message": label.message,
                    "file": null,
                    "line": null,
                    "column": null,
                    "endLine": null,
                    "endColumn": null,
                }),
            }
        })
        .collect();
    json!({
        "severity": diagnostic.severity.as_str(),
        "code": diagnostic.code,
        "message": diagnostic.message,
        "notes": diagnostic.notes,
        "labels": labels,
    })
}

/// Runs every semantic pass and lowering over `path`, reporting diagnostics
/// or a summary.
fn check_file(path: &Path, target: tsp_sema::CompilationTarget, json: bool) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => return report_read_error(path, &error, json),
    };

    let expanded = tsp_ir::expand_model(&model);
    let mut diagnostics = expanded.all_diagnostics();
    let summary = format!(
        "checked {}: {} module(s), {} symbol(s), {} expression(s)",
        path.display(),
        expanded.model.modules().len(),
        expanded.model.symbols().symbol_count(),
        expanded.model.checked().expr_types.len()
    );
    if expanded.has_errors() {
        // Front-end errors prevent meaningful lowering, but still report them.
        return finish_check(path, json, &diagnostics, expanded.model.sources(), &summary);
    }

    let program = tsp_ir::lower_program(&expanded.model);
    for diagnostic in program.diagnostics.iter() {
        if !diagnostics.contains(diagnostic) {
            diagnostics.push(diagnostic.clone());
        }
    }
    finish_check(path, json, &diagnostics, expanded.model.sources(), &summary)
}

fn finish_check(
    path: &Path,
    json: bool,
    diagnostics: &[tsp_diagnostics::Diagnostic],
    sources: &SourceMap,
    summary: &str,
) -> ExitCode {
    let error_count = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == tsp_diagnostics::Severity::Error)
        .count();
    let warning_count = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == tsp_diagnostics::Severity::Warning)
        .count();
    if json {
        let payload = serde_json::json!({
            "file": path.display().to_string(),
            "success": error_count == 0,
            "errorCount": error_count,
            "warningCount": warning_count,
            "diagnostics": diagnostics.iter().map(|diagnostic| diagnostic_json(diagnostic, sources)).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
        );
    } else if !diagnostics.is_empty() {
        eprintln!("{}", render_all(diagnostics, sources));
    }
    if error_count > 0 {
        return ExitCode::FAILURE;
    }
    if !json {
        if warning_count > 0 {
            println!("{summary}, 0 errors, {warning_count} warning(s)");
        } else {
            println!("{summary}, 0 errors");
        }
    }
    ExitCode::SUCCESS
}

/// Lowers `path` to Core IR and prints its human-readable dump.
fn ir_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let expanded = tsp_ir::expand_model(&model);
    let mut diagnostics = expanded.all_diagnostics();
    if expanded.has_errors() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
        return ExitCode::FAILURE;
    }

    let program = tsp_ir::lower_program(&expanded.model);
    for diagnostic in program.diagnostics.iter() {
        if !diagnostics.contains(diagnostic) {
            diagnostics.push(diagnostic.clone());
        }
    }
    if !diagnostics.is_empty() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
    }
    if program.diagnostics.has_errors() {
        return ExitCode::FAILURE;
    }
    print!("{}", tsp_ir::format_program(&program));
    ExitCode::SUCCESS
}

/// Runs analysis and JavaScript emission for `path`, printing diagnostics to
/// stderr when any stage reports errors.
fn compile_to_js(
    path: &Path,
    target: tsp_sema::CompilationTarget,
) -> Result<tsp_backend_js::JsEmitOutput, ExitCode> {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };

    let expanded = tsp_ir::expand_model(&model);
    let diagnostics = expanded.all_diagnostics();
    if expanded.has_errors() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
        return Err(ExitCode::FAILURE);
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
    }
    let model = expanded.model;

    let output = tsp_backend_js::compile_model(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Lowers and emits C11 for `path`, reporting diagnostics to stderr.
fn compile_to_native_c(
    path: &Path,
    target: tsp_sema::CompilationTarget,
) -> Result<tsp_backend_c::CEmitOutput, ExitCode> {
    let model = analyze_for_native(path, target)?;
    let output = tsp_backend_c::compile_model_to_c(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Runs analysis, macro expansion, and semantic checks for the native
/// backends, reporting diagnostics and returning the usable semantic model.
fn analyze_for_native(
    path: &Path,
    target: tsp_sema::CompilationTarget,
) -> Result<tsp_sema::SemanticModel, ExitCode> {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };

    let expanded = tsp_ir::expand_model(&model);
    let diagnostics = expanded.all_diagnostics();
    if expanded.has_errors() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
        return Err(ExitCode::FAILURE);
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
    }
    Ok(expanded.model)
}

fn report_native_error(error: String) {
    if error.starts_with("error") {
        eprintln!("{error}");
    } else {
        eprintln!("error: {error}");
    }
}

/// Compiles `path` to ESM JavaScript, C11 source, or a native executable.
fn build_file(
    path: &Path,
    target: &str,
    output_path: Option<&str>,
    emit_c: bool,
    force: bool,
    options: NativeOptions,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    match target {
        "js" => {
            if emit_c {
                eprintln!("error: --emit-c is only supported with --target native");
                return ExitCode::FAILURE;
            }
            if let Err(code) = reject_native_flags_for_js(&options) {
                return code;
            }
            let output = match compile_to_js(path, compilation_target) {
                Ok(output) => output,
                Err(code) => return code,
            };
            match output_path {
                Some(file) => {
                    if let Err(error) = fs::write(file, &output.code) {
                        eprintln!("error: failed to write {file}: {error}");
                        return ExitCode::FAILURE;
                    }
                }
                None => print!("{}", output.code),
            }
            ExitCode::SUCCESS
        }
        "native" => {
            if emit_c {
                let output = match compile_to_native_c(path, compilation_target) {
                    Ok(output) => output,
                    Err(code) => return code,
                };
                match output_path {
                    Some(file) => {
                        if let Err(error) = fs::write(file, &output.code) {
                            eprintln!("error: failed to write {file}: {error}");
                            return ExitCode::FAILURE;
                        }
                    }
                    None => print!("{}", output.code),
                }
                return ExitCode::SUCCESS;
            }

            let binary_path = match output_path {
                Some(file) => PathBuf::from(file),
                None => {
                    let stem = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .filter(|stem| !stem.is_empty())
                        .unwrap_or("tsp-program");
                    PathBuf::from(format!("./{stem}{}", std::env::consts::EXE_SUFFIX))
                }
            };
            if output_path.is_none() && binary_path.exists() && !force {
                eprintln!(
                    "error: {} already exists; pass --force to overwrite it",
                    binary_path.display()
                );
                return ExitCode::FAILURE;
            }
            let model = match analyze_for_native(path, compilation_target) {
                Ok(model) => model,
                Err(code) => return code,
            };
            if let Err(error) =
                tsp_backend_c::compile_model_to_binary(&model, &binary_path, &options)
            {
                report_native_error(error);
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("error: unsupported build target \"{other}\" (supported: js, native)");
            ExitCode::FAILURE
        }
    }
}

/// Compiles `path` to a temporary `.mjs` file or native executable and runs
/// it, inheriting stdio and forwarding the child exit status.
fn run_file(
    path: &Path,
    target: &str,
    options: NativeOptions,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    match target {
        "js" => {
            if let Err(code) = reject_native_flags_for_js(&options) {
                return code;
            }
            run_js_file(path, compilation_target)
        }
        "native" => run_native_file(path, options, compilation_target),
        other => {
            eprintln!("error: unsupported run target \"{other}\" (supported: js, native)");
            ExitCode::FAILURE
        }
    }
}

static NEXT_RUN_DIR: AtomicU64 = AtomicU64::new(0);

/// A uniquely created temporary directory removed when dropped.
struct TempRunDir {
    path: PathBuf,
}

impl TempRunDir {
    fn create() -> Result<Self, String> {
        for _ in 0..64 {
            let id = NEXT_RUN_DIR.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir()
                .join(format!("tsp-run-{}-{timestamp}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "failed to create temporary directory {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("failed to allocate a unique temporary directory".to_string())
    }
}

impl Drop for TempRunDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Resolves the Node.js executable from `TSP_NODE_BIN`, then `NODE`, then
/// `"node"`.
fn node_command() -> String {
    for key in ["TSP_NODE_BIN", "NODE"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "node".to_string()
}

/// Converts a child exit status to an [`ExitCode`], mapping Unix signal
/// termination to `128 + signal`.
fn exit_code_from_status(status: ExitStatus) -> ExitCode {
    if let Some(code) = status.code() {
        return if code == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::from((code & 0xff) as u8)
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return ExitCode::from(((128 + signal) & 0xff) as u8);
        }
    }
    ExitCode::FAILURE
}

fn run_js_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let output = match compile_to_js(path, target) {
        Ok(output) => output,
        Err(code) => return code,
    };

    let temp_dir = match TempRunDir::create() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let temp_path = temp_dir.path.join("program.mjs");
    if let Err(error) = fs::write(&temp_path, &output.code) {
        eprintln!("error: failed to write {}: {error}", temp_path.display());
        return ExitCode::FAILURE;
    }

    let node = node_command();
    let status = std::process::Command::new(&node)
        .arg(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    drop(temp_dir);

    match status {
        Ok(status) => exit_code_from_status(status),
        Err(error) => {
            eprintln!("error: failed to execute node (`{node}`): {error}");
            ExitCode::FAILURE
        }
    }
}

/// Compiles `path` to a temporary native executable, runs it with inherited
/// stdio, and forwards its exit status.
fn run_native_file(
    path: &Path,
    options: NativeOptions,
    target: tsp_sema::CompilationTarget,
) -> ExitCode {
    let model = match analyze_for_native(path, target) {
        Ok(model) => model,
        Err(code) => return code,
    };
    let temp_dir = match TempRunDir::create() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let temp_path = temp_dir
        .path
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    if let Err(error) = tsp_backend_c::compile_model_to_binary(&model, &temp_path, &options) {
        report_native_error(error);
        return ExitCode::FAILURE;
    }

    let status = std::process::Command::new(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    drop(temp_dir);

    match status {
        Ok(status) => exit_code_from_status(status),
        Err(error) => {
            eprintln!("error: failed to execute native binary: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns a one-line description of a top-level module item for CLI output.
fn describe_module_item(item: &tsp_syntax::ast::ModuleItem) -> &'static str {
    use tsp_syntax::ast::ModuleItem;
    match item {
        ModuleItem::Import(_) => "import declaration",
        ModuleItem::Export(_) => "export declaration",
        ModuleItem::ExportDefault(_) => "export default declaration",
        ModuleItem::Statement(statement) => statement_summary(&statement.kind),
    }
}

/// Returns a short label for a top-level statement.
fn statement_summary(kind: &tsp_syntax::ast::StmtKind) -> &'static str {
    use tsp_syntax::ast::{Declaration, StmtKind};
    match kind {
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::Class(_) => "class declaration",
            Declaration::Interface(_) => "interface declaration",
            Declaration::Enum(_) => "enum declaration",
            Declaration::TypeBlock(_) => "type declaration",
            Declaration::Function(_) => "function declaration",
            Declaration::Namespace(_) => "namespace declaration",
            Declaration::Annotation(_) => "annotation declaration",
            Declaration::Macro(_) => "macro declaration",
            Declaration::DeclareGlobal(_) => "declare global declaration",
        },
        StmtKind::Block(_) => "block statement",
        StmtKind::Variable(_) => "variable statement",
        StmtKind::TypeAlias(_) => "type alias statement",
        StmtKind::If(_) => "if statement",
        StmtKind::While(_) => "while statement",
        StmtKind::DoWhile(_) => "do-while statement",
        StmtKind::For(_) => "for statement",
        StmtKind::ForIn(_) => "for-in statement",
        StmtKind::ForOf(_) => "for-of statement",
        StmtKind::Return(_) => "return statement",
        StmtKind::Break(_) => "break statement",
        StmtKind::Continue(_) => "continue statement",
        StmtKind::Try(_) => "try statement",
        StmtKind::Expr { .. } => "expression statement",
    }
}
