use clap::{Arg, ArgAction, Command as ClapCommand};
use serde_json::json;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tsp::ast::SourceFileKind;
use tsp::check::{check_project_files_with_expansion, check_project_files_with_target};
use tsp::{
    resolve_source_with_kind_and_target, Architecture, CheckDiagnostic, CompilationTarget,
    EvaluationPhase, Platform,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliCommand {
    Parse(String),
    Resolve {
        path: String,
        target: CompilationTarget,
    },
    Check {
        paths: Vec<String>,
        json: bool,
        target: CompilationTarget,
    },
    Build {
        entry: String,
        output: Option<String>,
        emit: String,
        target: CompilationTarget,
    },
    Lsp,
}

fn main() -> ExitCode {
    let command = match parse_arguments(std::env::args_os()) {
        Ok(command) => command,
        Err(error) => error.exit(),
    };

    match command {
        CliCommand::Parse(path) => run_parse(&path),
        CliCommand::Resolve { path, target } => run_resolve(&path, target),
        CliCommand::Check {
            paths,
            json,
            target,
        } => run_check(&paths, json, target),
        CliCommand::Build {
            entry,
            output,
            emit,
            target,
        } => run_build(&entry, output.as_deref(), &emit, target),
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
        Some(("resolve", matches)) => Ok(CliCommand::Resolve {
            path: matches
                .get_one::<String>("source-file")
                .expect("clap requires the source-file argument")
                .clone(),
            target: target_from_matches(matches),
        }),
        Some(("check", matches)) => Ok(CliCommand::Check {
            paths: matches
                .get_many::<String>("paths")
                .expect("clap requires at least one path")
                .cloned()
                .collect(),
            json: matches.get_flag("json"),
            target: target_from_matches(matches),
        }),
        Some(("build", matches)) => Ok(CliCommand::Build {
            entry: matches
                .get_one::<String>("entry")
                .expect("clap requires the entry argument")
                .clone(),
            output: matches.get_one::<String>("out").cloned(),
            emit: matches
                .get_one::<String>("emit")
                .expect("clap provides the default backend")
                .clone(),
            target: target_from_matches(matches),
        }),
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
                .arg(source_file_argument())
                .args(target_arguments()),
        )
        .subcommand(
            ClapCommand::new("check")
                .about("Check files or directories and print compiler diagnostics")
                .arg(
                    Arg::new("paths")
                        .help("TSP source files or directories to check")
                        .required(true)
                        .num_args(1..)
                        .value_name("path"),
                )
                .arg(
                    Arg::new("json")
                        .help("Print machine-readable JSON diagnostics")
                        .long("json")
                        .action(ArgAction::SetTrue),
                )
                .args(target_arguments()),
        )
        .subcommand(
            ClapCommand::new("build")
                .about("Compile a TSP entry module to JavaScript or a native binary")
                .arg(
                    Arg::new("entry")
                        .help("TSP entry module to compile")
                        .required(true)
                        .value_name("entry"),
                )
                .arg(
                    Arg::new("out")
                        .help("Write the generated JavaScript to this file")
                        .long("out")
                        .short('o')
                        .value_name("file"),
                )
                .arg(
                    Arg::new("emit")
                        .help("Select the output backend")
                        .long("emit")
                        .value_name("backend")
                        .default_value("js")
                        .value_parser(["js", "native"]),
                )
                .args(target_arguments()),
        )
        .subcommand(ClapCommand::new("lsp").about("Run the TSP language server over stdio"))
}

fn source_file_argument() -> Arg {
    Arg::new("source-file")
        .help("TSP source file to process")
        .required(true)
        .value_name("source-file")
}

fn target_arguments() -> Vec<Arg> {
    vec![
        Arg::new("platform")
            .help("Compile for a target platform instead of the host")
            .long("platform")
            .value_name("platform")
            .value_parser(clap::value_parser!(Platform)),
        Arg::new("architecture")
            .help("Compile for a target architecture instead of the host")
            .long("architecture")
            .value_name("architecture")
            .value_parser(clap::value_parser!(Architecture)),
        Arg::new("evaluation")
            .help("Select compile-time or runtime conditional implementations")
            .long("evaluation")
            .value_name("phase")
            .value_parser(clap::value_parser!(EvaluationPhase)),
    ]
}

fn target_from_matches(matches: &clap::ArgMatches) -> CompilationTarget {
    let mut target = CompilationTarget::default();
    if let Some(platform) = matches.get_one::<Platform>("platform") {
        target.platform = *platform;
    }
    if let Some(architecture) = matches.get_one::<Architecture>("architecture") {
        target.architecture = *architecture;
    }
    if let Some(evaluation) = matches.get_one::<EvaluationPhase>("evaluation") {
        target.evaluation = *evaluation;
    }
    target
}

fn run_parse(path: &str) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(exit_code) => return exit_code,
    };

    match tsp::parse_for_path(&source, path) {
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

fn run_resolve(path: &str, target: CompilationTarget) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(exit_code) => return exit_code,
    };

    match resolve_source_with_kind_and_target(&source, SourceFileKind::detect(path), target) {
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

fn run_check(inputs: &[String], json_output: bool, target: CompilationTarget) -> ExitCode {
    let (paths, mut io_errors) = collect_source_files(inputs);
    if paths.is_empty() {
        if io_errors.is_empty() {
            eprintln!("error: no TSP source files found");
        } else {
            for error in &io_errors {
                eprintln!("error: {error}");
            }
        }
        return ExitCode::FAILURE;
    }

    let (files, load_errors) = check_project_files_with_target(&paths, target);
    io_errors.extend(load_errors.into_iter().map(|error| error.message));

    let error_count = files
        .iter()
        .map(|file| file.diagnostics.len())
        .sum::<usize>();
    let successful = error_count == 0 && io_errors.is_empty();

    if json_output {
        let value = json!({
            "files": files
                .iter()
                .map(|file| json!({
                    "path": file.path.to_string_lossy(),
                    "diagnostics": file
                        .diagnostics
                        .iter()
                        .map(|diagnostic| diagnostic_json(&file.source, diagnostic))
                        .collect::<Vec<_>>()
                }))
                .collect::<Vec<_>>(),
            "summary": {
                "files": files.len(),
                "errors": error_count,
                "ioErrors": io_errors.len()
            },
            "ioErrors": io_errors
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value)
                .expect("compiler diagnostics should serialize to JSON")
        );
    } else {
        for file in &files {
            for diagnostic in &file.diagnostics {
                print_check_diagnostic(&file.path, &file.source, diagnostic);
            }
        }
        for error in &io_errors {
            eprintln!("error: {error}");
        }
        if successful {
            println!("checked {} file(s); no diagnostics", files.len());
        } else {
            eprintln!(
                "checked {} file(s); found {} error(s)",
                files.len(),
                error_count
            );
        }
    }

    if successful {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run_lsp() -> ExitCode {
    match tsp_lsp::run_stdio() {
        Ok(code) => ExitCode::from(code as u8),
        Err(error) => {
            eprintln!("error: language server failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_build(entry: &str, output: Option<&str>, emit: &str, target: CompilationTarget) -> ExitCode {
    debug_assert!(
        emit == "js" || emit == "native",
        "clap restricts --emit to the supported backends"
    );

    let path = PathBuf::from(entry);
    let source = match read_source(entry) {
        Ok(source) => source,
        Err(exit_code) => return exit_code,
    };

    let output = output.map(PathBuf::from).unwrap_or_else(|| match emit {
        "native" => path.with_extension(""),
        _ => path.with_extension("mjs"),
    });

    if let Err(error) = ensure_output_is_not_entry(&path, &output) {
        eprintln!("error: {error}");
        return ExitCode::FAILURE;
    }

    let expanded = match check_build_project(entry, &path, &source, target) {
        Ok(expanded) => expanded,
        Err(exit_code) => return exit_code,
    };

    let result = match emit {
        "js" => tsp_backend_js::emit_expanded_project_with_options(
            ".",
            &path,
            &expanded,
            &tsp_backend_js::EmitOptions { target },
        ),
        "native" => tsp_backend_native::emit_expanded_project_with_options(
            ".",
            &path,
            &expanded,
            &tsp_backend_native::EmitOptions { target },
        ),
        _ => unreachable!("clap selects the emit backend"),
    };
    match result {
        Ok(emitted) => {
            if emit == "native" {
                link_native_llvm_ir(&emitted, &output)
            } else {
                if let Err(error) = write_output(&output, &emitted) {
                    eprintln!("error: could not write `{}`: {error}", output.display());
                    return ExitCode::FAILURE;
                }
                println!("wrote {}", output.display());
                ExitCode::SUCCESS
            }
        }
        Err(diagnostics) => {
            for diagnostic in &diagnostics {
                print_diagnostic(entry, &source, diagnostic);
            }
            ExitCode::FAILURE
        }
    }
}

/// Writes the generated LLVM IR to a temporary `.ll` file and compiles/links
/// it into a native executable with `clang`, then removes the temporary file.
fn link_native_llvm_ir(llvm_ir: &str, output: &Path) -> ExitCode {
    let directory = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let ir_path = directory.join(format!(
        ".tsp-native-{}.{}.ll",
        std::process::id(),
        unique_suffix()
    ));
    if let Err(error) = write_output(&ir_path, llvm_ir) {
        eprintln!("error: could not write `{}`: {error}", ir_path.display());
        return ExitCode::FAILURE;
    }

    let compiler = std::env::var_os("TSP_CLANG").unwrap_or_else(|| OsString::from("clang"));
    let mut command = std::process::Command::new(&compiler);
    command
        .arg("-Wno-override-module")
        .arg("-O2")
        .arg(&ir_path)
        .arg("-o")
        .arg(output);
    #[cfg(all(unix, not(target_os = "macos")))]
    command.arg("-lm");

    let status = command.status();
    let _ = fs::remove_file(&ir_path);

    match status {
        Ok(status) if status.success() => {
            println!("wrote {}", output.display());
            ExitCode::SUCCESS
        }
        Ok(status) => {
            eprintln!("error: linker failed with status {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!(
                "error: could not run `{}`: {error}",
                Path::new(&compiler).display()
            );
            ExitCode::FAILURE
        }
    }
}

/// Runs the full frontend pipeline over the entry and its transitive
/// dependencies before any code is generated, so a build never emits output
/// for a project that `tsp check` would reject. The macro-expanded modules
/// produced here are handed to the backend so macros never run twice.
fn check_build_project(
    entry: &str,
    path: &Path,
    source: &str,
    target: CompilationTarget,
) -> Result<tsp::ExpandedProject, ExitCode> {
    let (files, expanded, load_errors) =
        check_project_files_with_expansion(&[path.to_path_buf()], target);

    let mut failed = !load_errors.is_empty();
    for diagnostic in &load_errors {
        print_diagnostic(entry, source, diagnostic);
    }
    for file in &files {
        for diagnostic in &file.diagnostics {
            print_check_diagnostic(&file.path, &file.source, diagnostic);
            if diagnostic.diagnostic.severity.is_error() {
                failed = true;
            }
        }
    }

    if failed {
        eprintln!("error: build aborted because the project has errors");
        return Err(ExitCode::FAILURE);
    }
    Ok(expanded)
}

/// Refuses to write generated code over the entry source file.
///
/// The canonical path is authoritative: `canonicalize` already resolves
/// symlinks, junctions and `..`. On Unix, hard links are additionally caught
/// by comparing `dev`/`ino`, which is an exact identity with no false
/// positives. On Windows hard links are deliberately not detected, because
/// the only exact identity (`volume_serial_number` / `file_index`) is still
/// nightly-only under `windows_by_handle`, and a size/timestamp heuristic
/// could reject a legitimate output file that happens to share those values.
fn ensure_output_is_not_entry(entry: &Path, output: &Path) -> Result<(), String> {
    let entry_identity = normalized_path(entry)?;
    let output_identity = normalized_path(output)?;

    if entry_identity == output_identity || same_file(entry, output) {
        return Err(format!(
            "output `{}` resolves to the entry source file `{}`; refusing to overwrite it",
            output.display(),
            entry.display()
        ));
    }
    Ok(())
}

/// Resolves a path to a stable identity: canonical when it exists, otherwise
/// the canonical parent joined with the file name.
fn normalized_path(path: &Path) -> Result<PathBuf, String> {
    if let Ok(canonical) = fs::canonicalize(path) {
        return Ok(canonical);
    }

    let absolute = std::path::absolute(path)
        .map_err(|error| format!("could not resolve `{}`: {error}", path.display()))?;
    let name = absolute
        .file_name()
        .ok_or_else(|| format!("`{}` does not name a file", path.display()))?;
    let parent = match absolute.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent = fs::canonicalize(parent)
        .map_err(|error| format!("could not resolve `{}`: {error}", parent.display()))?;
    Ok(parent.join(name))
}

#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(left), fs::metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_left: &Path, _right: &Path) -> bool {
    // Hard links are intentionally not detected off Unix; see
    // `ensure_output_is_not_entry`. Canonical path comparison still rejects
    // symlinks, junctions and `..`, which are the realistic aliasing cases.
    false
}

/// Writes the generated module through a temporary file in the destination
/// directory so a failed write never leaves a truncated artifact behind.
fn write_output(output: &Path, contents: &str) -> Result<(), String> {
    use std::io::Write;

    let directory = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let file_name = output
        .file_name()
        .ok_or_else(|| format!("`{}` does not name a file", output.display()))?;

    let mut temporary_name = OsString::from(".");
    temporary_name.push(file_name);
    temporary_name.push(format!(".{}-{}", std::process::id(), unique_suffix()));
    let temporary = directory.join(temporary_name);

    let written = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, output)
    })();

    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(|error| error.to_string())
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default()
}

fn read_source(path: &str) -> Result<String, ExitCode> {
    fs::read_to_string(path).map_err(|error| {
        eprintln!("error: could not read `{path}`: {error}");
        ExitCode::FAILURE
    })
}

fn collect_source_files(inputs: &[String]) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut visited_directories = HashSet::new();

    for input in inputs {
        let path = PathBuf::from(input);
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                visit_directory(&path, &mut visited_directories, &mut files, &mut errors);
            }
            Ok(metadata) if metadata.is_file() => files.push(path),
            Ok(_) => errors.push(format!(
                "`{}` is neither a regular file nor a directory",
                path.display()
            )),
            Err(error) => errors.push(format!("could not inspect `{}`: {error}", path.display())),
        }
    }

    files.sort();
    files.dedup();
    (files, errors)
}

fn visit_directory(
    directory: &Path,
    visited: &mut HashSet<PathBuf>,
    files: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
) {
    let identity = fs::canonicalize(directory).unwrap_or_else(|_| directory.to_owned());
    if !visited.insert(identity) {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(format!(
                "could not read directory `{}`: {error}",
                directory.display()
            ));
            return;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                errors.push(format!(
                    "could not read an entry in `{}`: {error}",
                    directory.display()
                ));
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                errors.push(format!("could not inspect `{}`: {error}", path.display()));
                continue;
            }
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            visit_directory(&path, visited, files, errors);
        } else if file_type.is_file()
            && path.extension().is_some_and(|extension| extension == "tsp")
        {
            files.push(path);
        }
    }
}

fn print_diagnostic(path: &str, source: &str, diagnostic: &tsp::Diagnostic) {
    let (line, column) = diagnostic.line_column(source);
    let code = diagnostic
        .code
        .as_deref()
        .map(|code| format!("[{code}]"))
        .unwrap_or_default();
    eprintln!(
        "{path}:{line}:{column}: error{code}: {}",
        diagnostic.message
    );

    print_snippet(source, diagnostic, line, column);
}

fn print_check_diagnostic(path: &Path, source: &str, check_diagnostic: &CheckDiagnostic) {
    let diagnostic = &check_diagnostic.diagnostic;
    let (line, column) = diagnostic.line_column(source);
    let code = check_diagnostic.code();
    eprintln!(
        "{}:{line}:{column}: {}[{code}]: {}",
        path.display(),
        diagnostic.severity.as_str(),
        diagnostic.message
    );

    print_snippet(source, diagnostic, line, column);
}

fn print_snippet(source: &str, diagnostic: &tsp::Diagnostic, line: usize, column: usize) {
    if let Some(line_text) = source.lines().nth(line.saturating_sub(1)) {
        let ((_, start_column), (end_line, end_column)) = diagnostic.line_columns(source);
        let width = if end_line == line {
            end_column.saturating_sub(start_column).max(1)
        } else {
            1
        };
        eprintln!("{line_text}");
        eprintln!(
            "{}{}",
            " ".repeat(column.saturating_sub(1)),
            "^".repeat(width)
        );
    }
}

fn diagnostic_json(source: &str, diagnostic: &CheckDiagnostic) -> serde_json::Value {
    let ((start_line, start_column), (end_line, end_column)) =
        diagnostic.diagnostic.line_columns(source);
    json!({
        "phase": diagnostic.phase.label(),
        "code": diagnostic.code(),
        "message": diagnostic.diagnostic.message,
        "span": {
            "start": diagnostic.diagnostic.span.start,
            "end": diagnostic.diagnostic.span.end
        },
        "range": {
            "start": {
                "line": start_line,
                "column": start_column
            },
            "end": {
                "line": end_line,
                "column": end_column
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        parse_arguments, Architecture, CliCommand, CompilationTarget, EvaluationPhase, Platform,
    };

    #[test]
    fn parses_file_subcommands() {
        assert_eq!(
            parse_arguments(["tsp", "parse", "input.tsp"]).unwrap(),
            CliCommand::Parse("input.tsp".to_owned())
        );
        assert_eq!(
            parse_arguments(["tsp", "resolve", "input.tsp"]).unwrap(),
            CliCommand::Resolve {
                path: "input.tsp".to_owned(),
                target: CompilationTarget::default(),
            }
        );
    }

    #[test]
    fn parses_check_subcommand() {
        assert_eq!(
            parse_arguments(["tsp", "check", "src", "--json"]).unwrap(),
            CliCommand::Check {
                paths: vec!["src".to_owned()],
                json: true,
                target: CompilationTarget::default()
            }
        );
    }

    #[test]
    fn parses_explicit_resolve_target() {
        assert_eq!(
            parse_arguments([
                "tsp",
                "resolve",
                "input.tsp",
                "--platform",
                "freebsd",
                "--architecture",
                "riscv64",
                "--evaluation",
                "runtime",
            ])
            .unwrap(),
            CliCommand::Resolve {
                path: "input.tsp".to_owned(),
                target: CompilationTarget {
                    platform: Platform::FreeBSD,
                    architecture: Architecture::RISCV64,
                    evaluation: EvaluationPhase::Runtime,
                },
            }
        );
    }

    #[test]
    fn parses_explicit_check_target() {
        assert_eq!(
            parse_arguments([
                "tsp",
                "check",
                "src",
                "--platform",
                "windows",
                "--architecture",
                "arm64",
                "--evaluation",
                "compile-time"
            ])
            .unwrap(),
            CliCommand::Check {
                paths: vec!["src".to_owned()],
                json: false,
                target: CompilationTarget {
                    platform: Platform::Windows,
                    architecture: Architecture::ARM64,
                    evaluation: EvaluationPhase::CompileTime,
                }
            }
        );
    }

    #[test]
    fn accepts_stable_target_aliases_and_rejects_unknown_targets() {
        let command = parse_arguments([
            "tsp",
            "check",
            "src",
            "--platform",
            "darwin",
            "--architecture",
            "amd64",
        ])
        .unwrap();
        let CliCommand::Check { target, .. } = command else {
            panic!("expected a check command");
        };
        assert_eq!(target.platform, Platform::MacOS);
        assert_eq!(target.architecture, Architecture::X64);

        assert!(parse_arguments(["tsp", "check", "src", "--platform", "plan9"]).is_err());
        assert!(parse_arguments(["tsp", "check", "src", "--architecture", "mips"]).is_err());
        assert!(parse_arguments(["tsp", "check", "src", "--evaluation", "macro"]).is_err());
    }

    #[test]
    fn parses_lsp_subcommand() {
        assert_eq!(parse_arguments(["tsp", "lsp"]).unwrap(), CliCommand::Lsp);
    }

    #[test]
    fn parses_build_subcommand() {
        assert_eq!(
            parse_arguments(["tsp", "build", "app.tsp"]).unwrap(),
            CliCommand::Build {
                entry: "app.tsp".to_owned(),
                output: None,
                emit: "js".to_owned(),
                target: CompilationTarget::default(),
            }
        );
        assert_eq!(
            parse_arguments(["tsp", "build", "app.tsp", "-o", "app.mjs"]).unwrap(),
            CliCommand::Build {
                entry: "app.tsp".to_owned(),
                output: Some("app.mjs".to_owned()),
                emit: "js".to_owned(),
                target: CompilationTarget::default(),
            }
        );
        assert_eq!(
            parse_arguments([
                "tsp",
                "build",
                "app.tsp",
                "--platform",
                "linux",
                "--architecture",
                "arm64",
                "--evaluation",
                "compile-time",
            ])
            .unwrap(),
            CliCommand::Build {
                entry: "app.tsp".to_owned(),
                output: None,
                emit: "js".to_owned(),
                target: CompilationTarget {
                    platform: Platform::Linux,
                    architecture: Architecture::ARM64,
                    evaluation: EvaluationPhase::CompileTime,
                },
            }
        );
        assert!(parse_arguments(["tsp", "build", "app.tsp", "--emit", "wasm"]).is_err());
    }

    #[test]
    fn requires_source_file() {
        assert!(parse_arguments(["tsp", "parse"]).is_err());
        assert!(parse_arguments(["tsp", "check"]).is_err());
    }
}
