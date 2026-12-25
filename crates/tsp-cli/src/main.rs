//! TSP command-line entry point.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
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
                .about("Run lexing, parsing, name, type, and control-flow checks for a TSP file")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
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
                .about("Compile a TSP source file to an ES module")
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
                ),
        ))
        .subcommand(with_target_args(
            Command::new("run")
                .about("Compile a TSP source file and execute it with Node.js")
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
                ),
        ))
        .get_matches();

    let (command, sub) = matches
        .subcommand()
        .expect("subcommand is required by clap");
    let file = sub
        .get_one::<String>("file")
        .expect("file argument is required by clap");

    match command {
        "lex" => lex_file(Path::new(file)),
        "check" => {
            let target = match resolve_target(sub) {
                Ok(target) => target,
                Err(code) => return code,
            };
            check_file(Path::new(file), target)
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
                target,
            )
        }
        _ => unreachable!("clap only accepts known subcommands"),
    }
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
    let result = tsp_syntax::parse(source, sources.get(source).text());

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

/// Runs every semantic pass over `path`, reporting diagnostics or a summary.
fn check_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let expanded = tsp_ir::expand_model(&model);
    let diagnostics = expanded.all_diagnostics();
    if expanded.has_errors() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
        return ExitCode::FAILURE;
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
    }
    let model = expanded.model;

    println!(
        "checked {}: {} module(s), {} symbol(s), {} expression(s), 0 errors",
        path.display(),
        model.modules().len(),
        model.symbols().symbol_count(),
        model.checked().expr_types.len()
    );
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
    let diagnostics = expanded.all_diagnostics();
    if expanded.has_errors() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
        return ExitCode::FAILURE;
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!("{}", render_all(&diagnostics, expanded.model.sources()));
    }

    let program = tsp_ir::lower_program(&expanded.model);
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

    let output = tsp_backend_c::compile_model_to_c(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Compiles `path` to ESM JavaScript, C11 source, or a native executable.
fn build_file(
    path: &Path,
    target: &str,
    output_path: Option<&str>,
    emit_c: bool,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    match target {
        "js" => {
            if emit_c {
                eprintln!("error: --emit-c is only supported with --target native");
                return ExitCode::FAILURE;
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
            let output = match compile_to_native_c(path, compilation_target) {
                Ok(output) => output,
                Err(code) => return code,
            };
            if emit_c {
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
            if let Err(error) = tsp_backend_c::compile_c_to_binary(
                &output.code,
                &binary_path,
                &NativeOptions::default(),
            ) {
                eprintln!("error: {error}");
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

/// Compiles `path` to a temporary `.mjs` file and runs it with Node.js,
/// inheriting stdio and forwarding the child exit status.
fn run_file(
    path: &Path,
    target: &str,
    compilation_target: tsp_sema::CompilationTarget,
) -> ExitCode {
    match target {
        "js" => run_js_file(path, compilation_target),
        "native" => run_native_file(path, compilation_target),
        other => {
            eprintln!("error: unsupported run target \"{other}\" (supported: js, native)");
            ExitCode::FAILURE
        }
    }
}

fn run_js_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let output = match compile_to_js(path, target) {
        Ok(output) => output,
        Err(code) => return code,
    };

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path =
        std::env::temp_dir().join(format!("tsp-run-{}-{timestamp}.mjs", std::process::id()));
    if let Err(error) = fs::write(&temp_path, &output.code) {
        eprintln!("error: failed to write {}: {error}", temp_path.display());
        return ExitCode::FAILURE;
    }

    let status = std::process::Command::new("node")
        .arg(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    let _ = fs::remove_file(&temp_path);

    match status {
        Ok(status) => match status.code() {
            Some(0) => ExitCode::SUCCESS,
            Some(code) => ExitCode::from((code & 0xff) as u8),
            None => ExitCode::FAILURE,
        },
        Err(error) => {
            eprintln!("error: failed to execute node: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Compiles `path` to a temporary native executable, runs it with inherited
/// stdio, and forwards its exit status.
fn run_native_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let output = match compile_to_native_c(path, target) {
        Ok(output) => output,
        Err(code) => return code,
    };

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = std::env::temp_dir().join(format!(
        "tsp-run-{}-{timestamp}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    if let Err(error) =
        tsp_backend_c::compile_c_to_binary(&output.code, &temp_path, &NativeOptions::default())
    {
        eprintln!("error: {error}");
        return ExitCode::FAILURE;
    }

    let status = std::process::Command::new(&temp_path)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    let _ = fs::remove_file(&temp_path);

    match status {
        Ok(status) => match status.code() {
            Some(0) => ExitCode::SUCCESS,
            Some(code) => ExitCode::from((code & 0xff) as u8),
            None => ExitCode::FAILURE,
        },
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
