//! Modular JavaScript (ES module, Node.js 22+) backend for TSP.
//!
//! The backend consumes the macro-expanded AST produced by the frontend and
//! emits a standalone ES module. Core TSP language constructs are supported;
//! anything outside that subset produces a backend-unsupported diagnostic
//! instead of being dropped or misinterpreted.

mod emit;
mod modules;
mod names;
mod runtime;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use tsp::ast::{SourceFile, Statement, StatementKind};
use tsp::{Diagnostic, Span};

pub(crate) const PROCESS_MODULE: &str = "std/process";

/// Base name for the generated node:process stdout alias.
///
/// The final name is always suffixed until it does not occur anywhere in the
/// syntax tree, so no user binding can shadow or redeclare it.
const INTERNAL_STDOUT: &str = "__tsp_stdout";

/// Base name for the generated node:process stderr alias.
const INTERNAL_STDERR: &str = "__tsp_stderr";

/// Identifiers that JavaScript rejects wherever an identifier is expected.
///
/// This covers ECMAScript reserved words, the strict-mode reserved words and
/// await, which is reserved in module goal.
const JS_RESERVED_WORDS: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Identifiers that are only rejected when they are bound.
///
/// eval and arguments may still be referenced, but strict mode forbids
/// declaring them.
const JS_UNBINDABLE_NAMES: &[&str] = &["arguments", "eval"];

/// Options for JavaScript emission.
#[derive(Debug, Clone, Default)]
pub struct EmitOptions {}

/// Emits a JavaScript module for an in-memory source file.
pub fn emit_module(source: &str, path: &Path) -> Result<String, Vec<Diagnostic>> {
    emit_module_with_options(source, path, &EmitOptions::default())
}

/// Emits a JavaScript module for an in-memory source file with options.
pub fn emit_module_with_options(
    source: &str,
    path: &Path,
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let source_file = match std::fs::read_to_string(path) {
        Ok(on_disk) => {
            if on_disk != source {
                return Err(vec![Diagnostic::error_with_code(
                    Span::empty(0),
                    "project-load",
                    format!(
                        "`{}` 的磁盘内容与传入的源码不一致；为避免静默丢失相对模块导入，后端拒绝继续",
                        path.display()
                    ),
                )]);
            }
            tsp::expand_path(path)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => tsp::expand(source)?,
        Err(error) => {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to read `{}`: {error}", path.display()),
            )]);
        }
    };
    emit_source_file(&source_file)
}

const OPERATOR_PROTOCOLS: &[&str] = &[
    "Addition",
    "Subtraction",
    "Multiplication",
    "Division",
    "Remainder",
    "Exponentiation",
    "BitwiseAnd",
    "BitwiseOr",
    "BitwiseXor",
    "LeftShift",
    "RightShift",
    "UnsignedRightShift",
    "Positive",
    "Negation",
    "LogicalNot",
    "BitwiseNot",
    "IndexReadable",
    "IndexWritable",
    "Equatable",
    "Comparable",
    "Concatenable",
];

fn operators_enabled(used_names: &BTreeSet<String>) -> bool {
    OPERATOR_PROTOCOLS
        .iter()
        .any(|protocol| used_names.contains(*protocol))
}

/// Emits a JavaScript module for a file-backed project entry, bundling the
/// relative module graph into one self-contained ES module.
pub fn emit_project(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
) -> Result<String, Vec<Diagnostic>> {
    let root = root.as_ref();
    let entry = entry.as_ref();
    let entry_path = if entry.is_absolute() {
        entry.to_path_buf()
    } else {
        root.join(entry)
    };
    let mut loaded = Vec::new();
    let mut visited = BTreeSet::new();
    load_module_graph(&entry_path, &mut visited, &mut loaded)?;

    let mut used_names = BTreeSet::new();
    let mut interfaces = modules::InterfaceDefaults::default();
    let mut interface_names = BTreeSet::new();
    let mut class_names = BTreeSet::new();
    let mut enums = HashMap::new();
    let mut existing_values = BTreeSet::new();
    for unit in &loaded {
        used_names.extend(names::NameCollector::collect(&unit.source_file));
        interfaces.merge(modules::InterfaceDefaults::collect(&unit.source_file));
        modules::collect_interface_names(&unit.source_file, &mut interface_names);
        modules::collect_class_names(&unit.source_file, &mut class_names);
        enums.extend(modules::collect_enum_categories(&unit.source_file));
        existing_values.extend(modules::collect_top_level_value_names(&unit.source_file));
    }
    let ops = operators_enabled(&used_names)
        || loaded
            .iter()
            .any(|unit| imports_operator_module(&unit.source_file));
    let mut runtime = runtime::Runtime::new(&used_names);
    let path_vars: HashMap<PathBuf, String> = loaded
        .iter()
        .enumerate()
        .map(|(index, unit)| (unit.path.clone(), format!("__tsp_module_{index}")))
        .collect();

    let mut bodies = String::new();
    for unit in &loaded {
        let module_var = path_vars[&unit.path].clone();
        let mut imports = HashMap::new();
        for source in relative_sources(&unit.source_file) {
            if let Some(dep) =
                resolve_module_path(unit.path.parent().unwrap_or(Path::new(".")), &source)
            {
                if let Some(var) = path_vars.get(&dep) {
                    imports.insert(source, var.clone());
                }
            }
        }
        let emitter = emit::Emitter::new(
            runtime,
            used_names.clone(),
            interfaces.clone(),
            interface_names.clone(),
            class_names.clone(),
            enums.clone(),
            existing_values.clone(),
            ops,
            Some(emit::BundleContext {
                module_var,
                imports,
                exports: Vec::new(),
            }),
        );
        let mut emitter = emitter;
        emitter.emit_statements(&unit.source_file.statements);
        let (body, diagnostics, next_runtime) = emitter.finish();
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        runtime = next_runtime;
        bodies.push_str(&body);
    }

    let import_console = loaded.iter().any(|unit| {
        unit.source_file
            .statements
            .iter()
            .any(imports_process_console)
    });
    let mut output = String::new();
    if import_console {
        let stdout = unique_internal_name(INTERNAL_STDOUT, &used_names);
        let stderr = unique_internal_name(INTERNAL_STDERR, &used_names);
        output.push_str(&prelude(&stdout, &stderr));
        output.push_str("\n\n");
        output.push_str(&prelude_extras(&stdout, &stderr));
    }
    let runtime_code = runtime.render();
    if !runtime_code.is_empty() {
        output.push_str(&runtime_code);
    }
    output.push_str(&bodies);
    Ok(output)
}

struct LoadedModule {
    path: PathBuf,
    source_file: SourceFile,
}

fn load_module_graph(
    path: &Path,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut Vec<LoadedModule>,
) -> Result<(), Vec<Diagnostic>> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical.clone()) {
        return Ok(());
    }
    let source_file = tsp::expand_path(path)?;
    let base = canonical.parent().unwrap_or(Path::new(".")).to_path_buf();
    for source in relative_sources(&source_file) {
        let Some(dep) = resolve_module_path(&base, &source) else {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to resolve module {source} from {}", path.display()),
            )]);
        };
        load_module_graph(&dep, visited, out)?;
    }
    out.push(LoadedModule {
        path: canonical,
        source_file,
    });
    Ok(())
}

fn resolve_module_path(base: &Path, source: &str) -> Option<PathBuf> {
    // Accept both Unix and Windows separators in import specifiers, then
    // resolve `.` and `..` lexically so the result matches the canonical
    // module keys produced by `load_module_graph`.
    let joined = base.join(source.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR));
    let joined = normalise_path(&joined);
    let mut candidates = vec![joined.clone(), joined.with_extension("tsp")];
    candidates.push(joined.join("index.tsp"));
    candidates.into_iter().find_map(|candidate| {
        candidate
            .is_file()
            .then(|| canonical_or_normalise(&candidate))
    })
}

fn canonical_or_normalise(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| normalise_path(path))
}

fn normalise_path(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => output.push(prefix.as_os_str()),
            Component::RootDir => output.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            Component::Normal(part) => output.push(part),
        }
    }
    output
}

fn imports_operator_module(source_file: &SourceFile) -> bool {
    source_file.statements.iter().any(|statement| {
        if let StatementKind::Import(declaration) = &statement.kind {
            return declaration.source.value == "std/operator";
        }
        false
    })
}

fn collect_sources_from_statement(statement: &Statement, out: &mut Vec<String>) {
    match &statement.kind {
        StatementKind::Import(declaration) => {
            if declaration.source.value.starts_with('.') {
                out.push(declaration.source.value.clone());
            }
        }
        StatementKind::Export(declaration) => match &declaration.kind {
            tsp::ast::ExportKind::Named {
                source: Some(source),
                ..
            } => {
                if source.value.starts_with('.') {
                    out.push(source.value.clone());
                }
            }
            tsp::ast::ExportKind::All { source, .. } => {
                if source.value.starts_with('.') {
                    out.push(source.value.clone());
                }
            }
            tsp::ast::ExportKind::Declaration(inner)
            | tsp::ast::ExportKind::DefaultDeclaration(inner) => {
                collect_sources_from_statement(inner, out);
            }
            _ => {}
        },
        _ => {}
    }
}

fn relative_sources(source_file: &SourceFile) -> Vec<String> {
    let mut out = Vec::new();
    for statement in &source_file.statements {
        collect_sources_from_statement(statement, &mut out);
    }
    out
}

fn emit_source_file(source_file: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    let used_names = names::NameCollector::collect(source_file);
    let interfaces = modules::InterfaceDefaults::collect(source_file);
    let mut interface_names = BTreeSet::new();
    modules::collect_interface_names(source_file, &mut interface_names);
    let mut class_names = BTreeSet::new();
    modules::collect_class_names(source_file, &mut class_names);
    let enums = modules::collect_enum_categories(source_file);
    let existing_values = modules::collect_top_level_value_names(source_file);
    let ops = operators_enabled(&used_names);
    let runtime = runtime::Runtime::new(&used_names);
    let mut emitter = emit::Emitter::new(
        runtime,
        used_names.clone(),
        interfaces,
        interface_names,
        class_names,
        enums,
        existing_values,
        ops,
        None,
    );
    emitter.emit_statements(&source_file.statements);
    let (body, diagnostics, runtime) = emitter.finish();

    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let mut output = String::new();
    if source_file.statements.iter().any(imports_process_console) {
        let stdout = unique_internal_name(INTERNAL_STDOUT, &used_names);
        let stderr = unique_internal_name(INTERNAL_STDERR, &used_names);
        output.push_str(&prelude(&stdout, &stderr));
        output.push_str("\n\n");
        output.push_str(&prelude_extras(&stdout, &stderr));
    }
    let runtime_code = runtime.render();
    if !runtime_code.is_empty() {
        output.push_str(&runtime_code);
    }
    output.push_str(&body);
    Ok(output)
}

/// Builds the generated std/process Console prelude.
fn prelude(stdout: &str, _stderr: &str) -> String {
    format!(
        "import {{ stdout as {stdout} }} from \"node:process\";\n\
         const Console = {{ log(message) {{ {stdout}.write(message + \"\\n\") }} }};"
    )
}

fn prelude_extras(stdout: &str, stderr: &str) -> String {
    format!(
        "import {{ stderr as {stderr} }} from \"node:process\";\n\
         Console.log = function (...args) {{ let line = \"\"; for (let index = 0; index < args.length; index += 1) {{ if (index > 0) line += \" \"; line += \"\" + args[index]; }} {stdout}.write(line + \"\\n\"); }};\n\
         Console.warn = function (...args) {{ let line = \"\"; for (let index = 0; index < args.length; index += 1) {{ if (index > 0) line += \" \"; line += \"\" + args[index]; }} {stderr}.write(line + \"\\n\"); }};\n\
         Console.info = Console.log;\n\
         Console.debug = Console.log;\n\
         Console.error = Console.warn;\n\n"
    )
}

fn unique_internal_name(base: &str, used: &BTreeSet<String>) -> String {
    let mut candidate = base.to_owned();
    let mut suffix = 1usize;
    while used.contains(&candidate) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

fn imports_process_console(statement: &Statement) -> bool {
    let StatementKind::Import(declaration) = &statement.kind else {
        return false;
    };
    !declaration.is_type_only
        && declaration.source.value == PROCESS_MODULE
        && declaration.named_imports.iter().any(|specifier| {
            !specifier.is_type_only
                && specifier
                    .imported
                    .as_identifier()
                    .is_some_and(|imported| imported.name == "Console")
        })
}

/// Whether a statement only exists at compile time and emits no runtime code.
pub(crate) fn is_compile_time_statement(statement: &Statement) -> bool {
    matches!(
        statement.kind,
        StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
    )
}

pub(crate) fn reserved_word(name: &str) -> bool {
    JS_RESERVED_WORDS.contains(&name)
}

pub(crate) fn unbindable_name(name: &str) -> bool {
    reserved_word(name) || JS_UNBINDABLE_NAMES.contains(&name)
}

pub(crate) fn js_string(value: &str) -> String {
    let mut rendered = String::with_capacity(value.len() + 2);
    rendered.push('"');
    for character in value.chars() {
        match character {
            '"' => rendered.push_str("\\\""),
            '\\' => rendered.push_str("\\\\"),
            '\n' => rendered.push_str("\\n"),
            '\r' => rendered.push_str("\\r"),
            '\t' => rendered.push_str("\\t"),
            '\u{08}' => rendered.push_str("\\b"),
            '\u{0c}' => rendered.push_str("\\f"),
            '\u{2028}' => rendered.push_str("\\u2028"),
            '\u{2029}' => rendered.push_str("\\u2029"),
            character if (character as u32) < 0x20 => {
                rendered.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => rendered.push(character),
        }
    }
    rendered.push('"');
    rendered
}
