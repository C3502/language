//! TSP command-line entry point.

use std::fs;
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Arg, ArgAction, Command};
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
        .subcommand(
            Command::new("check")
                .about("Run lexing, parsing, name, type, and control-flow checks for a TSP file")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                ),
        )
        .subcommand(
            Command::new("ir")
                .about("Lower a TSP file to desugared Core IR and print the readable dump")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                ),
        )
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
        .subcommand(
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
                        .help("Output target (currently only \"js\")"),
                )
                .arg(
                    Arg::new("output")
                        .short('o')
                        .long("output")
                        .value_name("FILE")
                        .help("Write the generated JavaScript to FILE instead of stdout"),
                ),
        )
        .subcommand(
            Command::new("run")
                .about("Compile a TSP source file and execute it with Node.js")
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Path to the source file"),
                ),
        )
        .get_matches();

    let (command, sub) = matches
        .subcommand()
        .expect("subcommand is required by clap");
    let file = sub
        .get_one::<String>("file")
        .expect("file argument is required by clap");

    match command {
        "lex" => lex_file(Path::new(file)),
        "check" => check_file(Path::new(file)),
        "ir" => ir_file(Path::new(file)),
        "parse" => parse_file(Path::new(file), sub.get_flag("debug-ast")),
        "build" => build_file(
            Path::new(file),
            sub.get_one::<String>("target")
                .map(String::as_str)
                .unwrap_or("js"),
            sub.get_one::<String>("output").map(String::as_str),
        ),
        "run" => run_file(Path::new(file)),
        _ => unreachable!("clap only accepts known subcommands"),
    }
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
fn check_file(path: &Path) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file(path) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    if model.has_errors() {
        let diagnostics = model.diagnostics();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return ExitCode::FAILURE;
    }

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
fn ir_file(path: &Path) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file(path) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    if model.has_errors() {
        let diagnostics = model.diagnostics();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return ExitCode::FAILURE;
    }

    let program = tsp_ir::lower_program(&model);
    print!("{}", tsp_ir::format_program(&program));
    ExitCode::SUCCESS
}

/// Runs analysis and JavaScript emission for `path`, printing diagnostics to
/// stderr when any stage reports errors.
fn compile_to_js(path: &Path) -> Result<tsp_backend_js::JsEmitOutput, ExitCode> {
    let model = match tsp_sema::SemanticModel::analyze_disk_file(path) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };

    if model.has_errors() {
        let diagnostics = model.diagnostics();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }

    let output = tsp_backend_js::compile_model(&model);
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Compiles `path` to ESM JavaScript and either writes it to `output_path` or
/// prints it to stdout.
fn build_file(path: &Path, target: &str, output_path: Option<&str>) -> ExitCode {
    if target != "js" {
        eprintln!("error: unsupported build target \"{target}\" (supported: js)");
        return ExitCode::FAILURE;
    }

    let output = match compile_to_js(path) {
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

/// Compiles `path` to a temporary `.mjs` file and runs it with Node.js,
/// inheriting stdio and forwarding the child exit status.
fn run_file(path: &Path) -> ExitCode {
    let output = match compile_to_js(path) {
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
        StmtKind::Expr(_) => "expression statement",
    }
}
