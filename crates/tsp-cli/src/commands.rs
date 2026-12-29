//! TSP front-end and build commands.

use crate::cli::reject_native_flags_for_js;
use crate::diagnostics::{
    finish_check, render_diagnostic_parts, report_native_error, report_read_error,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tsp_backend_c::NativeOptions;
use tsp_diagnostics::{render_all, SourceMap};

pub(crate) fn lex_file(path: &Path) -> ExitCode {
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
pub(crate) fn parse_file(path: &Path, debug_ast: bool) -> ExitCode {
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

/// Runs every semantic pass and lowering over `path`, reporting diagnostics
/// or a summary.
pub(crate) fn check_file(path: &Path, target: tsp_sema::CompilationTarget, json: bool) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => return report_read_error(path, &error, json),
    };

    let expanded = tsp_ir::expand_model(&model);
    let mut semantic_diagnostics = expanded.model.diagnostics();
    let summary = format!(
        "checked {}: {} module(s), {} symbol(s), {} expression(s)",
        path.display(),
        expanded.model.modules().len(),
        expanded.model.symbols().symbol_count(),
        expanded.model.checked().expr_types.len()
    );
    if !expanded.has_errors() {
        let program = tsp_ir::lower_program(&expanded.model);
        for diagnostic in program.diagnostics.iter() {
            if !expanded.diagnostics.contains(diagnostic)
                && !semantic_diagnostics.contains(diagnostic)
            {
                semantic_diagnostics.push(diagnostic.clone());
            }
        }
    }
    finish_check(
        path,
        json,
        &[
            (expanded.diagnostics.as_slice(), expanded.raw_sources()),
            (semantic_diagnostics.as_slice(), expanded.model.sources()),
        ],
        &summary,
    )
}

/// Lowers `path` to Core IR and prints its human-readable dump.
pub(crate) fn ir_file(path: &Path, target: tsp_sema::CompilationTarget) -> ExitCode {
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let expanded = tsp_ir::expand_model(&model);
    let mut semantic_diagnostics = expanded.model.diagnostics();
    if expanded.has_errors() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
        return ExitCode::FAILURE;
    }

    let program = tsp_ir::lower_program(&expanded.model);
    for diagnostic in program.diagnostics.iter() {
        if !expanded.diagnostics.contains(diagnostic) && !semantic_diagnostics.contains(diagnostic)
        {
            semantic_diagnostics.push(diagnostic.clone());
        }
    }
    if !expanded.diagnostics.is_empty() || !semantic_diagnostics.is_empty() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
    }
    if program.diagnostics.has_errors() {
        return ExitCode::FAILURE;
    }
    print!("{}", tsp_ir::format_program(&program));
    ExitCode::SUCCESS
}

/// Runs analysis and JavaScript emission for `path`, printing diagnostics to
/// stderr when any stage reports errors.
pub(crate) fn compile_to_js(
    path: &Path,
    target: tsp_sema::CompilationTarget,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<tsp_backend_js::JsEmitOutput, ExitCode> {
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };

    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let expanded = tsp_ir::expand_model(&model);
    let semantic_diagnostics = expanded.model.diagnostics();
    if expanded.has_errors() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
        return Err(ExitCode::FAILURE);
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
    }
    let model = expanded.model;

    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let output = tsp_backend_js::compile_model(&model);
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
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
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<tsp_backend_c::CEmitOutput, ExitCode> {
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let model = analyze_for_native(path, target, interrupt)?;
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let output = tsp_backend_c::compile_model_to_c(&model);
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    if output.diagnostics.has_errors() {
        let diagnostics = output.diagnostics.clone().into_vec();
        eprintln!("{}", render_all(&diagnostics, model.sources()));
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Runs analysis, macro expansion, and semantic checks for the native
/// backends, reporting diagnostics and returning the usable semantic model.
pub(crate) fn analyze_for_native(
    path: &Path,
    target: tsp_sema::CompilationTarget,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Result<tsp_sema::SemanticModel, ExitCode> {
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let model = match tsp_sema::SemanticModel::analyze_disk_file_with_target(path, target) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("error: failed to read {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };

    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let expanded = tsp_ir::expand_model(&model);
    if is_interrupted(interrupt) {
        return Err(ExitCode::from(130));
    }
    let semantic_diagnostics = expanded.model.diagnostics();
    if expanded.has_errors() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
        return Err(ExitCode::FAILURE);
    }
    if !expanded.diagnostics.is_empty() {
        eprintln!(
            "{}",
            render_diagnostic_parts(&[
                (expanded.diagnostics.as_slice(), expanded.raw_sources()),
                (semantic_diagnostics.as_slice(), expanded.model.sources()),
            ])
        );
    }
    Ok(expanded.model)
}

fn is_interrupted(interrupt: Option<&Arc<AtomicBool>>) -> bool {
    interrupt.is_some_and(|flag| flag.load(Ordering::SeqCst))
}

fn write_generated_output(
    path: &str,
    code: &str,
    interrupt: Option<&Arc<AtomicBool>>,
) -> Option<ExitCode> {
    if is_interrupted(interrupt) {
        return Some(ExitCode::from(130));
    }
    let output = Path::new(path);
    let existed = output.exists();
    if let Err(error) = fs::write(output, code) {
        eprintln!("error: failed to write {path}: {error}");
        return Some(ExitCode::FAILURE);
    }
    if is_interrupted(interrupt) {
        if !existed {
            let _ = fs::remove_file(output);
        }
        return Some(ExitCode::from(130));
    }
    None
}

/// Compiles `path` to ESM JavaScript, C11 source, or a native executable.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_file(
    path: &Path,
    target: &str,
    output_path: Option<&str>,
    emit_c: bool,
    force: bool,
    options: NativeOptions,
    compilation_target: tsp_sema::CompilationTarget,
    interrupt: Option<Arc<AtomicBool>>,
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
            let output = match compile_to_js(path, compilation_target, interrupt.as_ref()) {
                Ok(output) => output,
                Err(code) => return code,
            };
            match output_path {
                Some(file) => {
                    if let Some(code) =
                        write_generated_output(file, &output.code, interrupt.as_ref())
                    {
                        return code;
                    }
                }
                None => {
                    if is_interrupted(interrupt.as_ref()) {
                        return ExitCode::from(130);
                    }
                    print!("{}", output.code);
                }
            }
            ExitCode::SUCCESS
        }
        "native" => {
            if emit_c {
                let output = match compile_to_native_c(path, compilation_target, interrupt.as_ref())
                {
                    Ok(output) => output,
                    Err(code) => return code,
                };
                match output_path {
                    Some(file) => {
                        if let Some(code) =
                            write_generated_output(file, &output.code, interrupt.as_ref())
                        {
                            return code;
                        }
                    }
                    None => {
                        if is_interrupted(interrupt.as_ref()) {
                            return ExitCode::from(130);
                        }
                        print!("{}", output.code);
                    }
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
            if is_interrupted(interrupt.as_ref()) {
                return ExitCode::from(130);
            }
            let existed = binary_path.exists();
            let model = match analyze_for_native(path, compilation_target, interrupt.as_ref()) {
                Ok(model) => model,
                Err(code) => return code,
            };
            if is_interrupted(interrupt.as_ref()) {
                return ExitCode::from(130);
            }
            if let Err(error) =
                tsp_backend_c::compile_model_to_binary(&model, &binary_path, &options)
            {
                if error == "native compilation interrupted" {
                    return ExitCode::from(130);
                }
                report_native_error(error);
                return ExitCode::FAILURE;
            }
            if is_interrupted(interrupt.as_ref()) {
                if !existed {
                    let _ = fs::remove_file(&binary_path);
                }
                return ExitCode::from(130);
            }
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("error: unsupported build target \"{other}\" (supported: js, native)");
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn pre_set_interrupt_aborts_javascript_front_end() {
        let interrupt = Arc::new(AtomicBool::new(true));
        let result = compile_to_js(
            Path::new("missing-for-interrupt-test.tsp"),
            tsp_sema::CompilationTarget::host(),
            Some(&interrupt),
        );
        assert!(matches!(result, Err(code) if code == ExitCode::from(130)));
    }

    #[test]
    fn pre_set_interrupt_aborts_native_front_end() {
        let interrupt = Arc::new(AtomicBool::new(true));
        let result = analyze_for_native(
            Path::new("missing-for-interrupt-test.tsp"),
            tsp_sema::CompilationTarget::host(),
            Some(&interrupt),
        );
        assert!(matches!(result, Err(code) if code == ExitCode::from(130)));
    }
}
