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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use tsp::ast::{SourceFile, Statement, StatementKind};
use tsp::{Diagnostic, Span};

pub(crate) const PROCESS_MODULE: &str = "std/process";

/// Standard library modules that only exist while the compiler runs.
///
/// `std/ast` exposes the compiler AST surface used by macros and `std/types`
/// exposes utility types. Neither has a runtime representation, so importing
/// from them must not produce any runtime import statement.
pub(crate) const COMPILE_TIME_MODULES: &[&str] = &["std/ast", "std/types"];

/// Whether the module specifier names a compile-time-only standard library
/// module.
pub(crate) fn is_compile_time_module(source: &str) -> bool {
    COMPILE_TIME_MODULES.contains(&source)
}

/// Base name for the generated std/process Console alias.
///
/// The final name is always suffixed until it does not occur anywhere in the
/// syntax tree, so no user binding can shadow or redeclare it.
const INTERNAL_CONSOLE: &str = "__tsp_console";

/// Base name for the generated std/process Process class alias.
const INTERNAL_PROCESS: &str = "__tsp_process";

/// Base name for the generated node:process default export alias.
const INTERNAL_NODE_PROCESS: &str = "__tsp_node_process";

/// Base name for the generated node:process stdout alias.
///
/// The final name is always suffixed until it does not occur anywhere in the
/// syntax tree, so no user binding can shadow or redeclare it.
const INTERNAL_STDOUT: &str = "__tsp_stdout";

/// Base name for the generated node:process stderr alias.
const INTERNAL_STDERR: &str = "__tsp_stderr";

/// Internal identifiers used by the generated `std/process` prelude.
#[derive(Debug, Clone)]
pub(crate) struct ProcessBindings {
    pub(crate) console: String,
    pub(crate) process: String,
    pub(crate) node_process: String,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl ProcessBindings {
    fn new(used: &BTreeSet<String>) -> Self {
        let mut taken = used.clone();
        let mut allocate = |base: &str| {
            let name = unique_internal_name(base, &taken);
            taken.insert(name.clone());
            name
        };
        Self {
            console: allocate(INTERNAL_CONSOLE),
            process: allocate(INTERNAL_PROCESS),
            node_process: allocate(INTERNAL_NODE_PROCESS),
            stdout: allocate(INTERNAL_STDOUT),
            stderr: allocate(INTERNAL_STDERR),
        }
    }
}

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
#[derive(Debug, Clone, Copy, Default)]
pub struct EmitOptions {
    pub target: tsp::CompilationTarget,
}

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
            tsp::expand_project_with_target(".", path, _options.target)?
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
    let shaken = tsp::tree_shake_file(
        &source_file,
        tsp::TreeShakeRoots::EntryExportsAndSideEffects,
    );
    let source_file = restore_namespace_declarations(&source_file, shaken);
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
    emit_project_with_options(root, entry, &EmitOptions::default())
}

/// Emits a bundled JavaScript project for a specific compilation target.
pub fn emit_project_with_options(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    options: &EmitOptions,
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
    load_module_graph(&entry_path, options.target, &mut visited, &mut loaded)?;
    emit_loaded_project(&entry_path, loaded)
}

/// Emits a bundled JavaScript project from modules that were already
/// macro-expanded by the frontend check pipeline.
///
/// Unlike [`emit_project_with_options`], this entry point never re-parses the
/// project or re-executes compile-time macros, so each macro invocation runs
/// at most once for a whole build.
pub fn emit_expanded_project_with_options(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
    expanded: &tsp::ExpandedProject,
    _options: &EmitOptions,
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
    load_expanded_module_graph(&entry_path, expanded, &mut visited, &mut loaded)?;
    emit_loaded_project(&entry_path, loaded)
}

fn emit_loaded_project(
    entry_path: &Path,
    mut loaded: Vec<LoadedModule>,
) -> Result<String, Vec<Diagnostic>> {
    let entry_canonical =
        std::fs::canonicalize(entry_path).unwrap_or_else(|_| entry_path.to_path_buf());
    let modules_map: BTreeMap<PathBuf, SourceFile> = loaded
        .iter()
        .map(|unit| (unit.path.clone(), unit.source_file.clone()))
        .collect();
    let shaken = tsp::tree_shake_project(
        &entry_canonical,
        &modules_map,
        tsp::TreeShakeRoots::EntryExportsAndSideEffects,
    );
    loaded = loaded
        .into_iter()
        .filter_map(|mut unit| {
            let source_file = shaken.get(&unit.path)?.clone();
            let restored = restore_namespace_declarations(&unit.source_file, source_file);
            unit.source_file = restored;
            Some(unit)
        })
        .collect();

    let mut used_names = BTreeSet::new();
    let mut interfaces = modules::InterfaceDefaults::default();
    let mut interface_names = BTreeSet::new();
    let mut class_names = BTreeSet::new();
    let mut method_names = BTreeSet::new();
    let mut enums = HashMap::new();
    let mut existing_values = BTreeSet::new();
    let mut compile_time_names = BTreeSet::new();
    for unit in &loaded {
        used_names.extend(names::NameCollector::collect(&unit.source_file));
        interfaces.merge(modules::InterfaceDefaults::collect(&unit.source_file));
        modules::collect_interface_names(&unit.source_file, &mut interface_names);
        modules::collect_class_names(&unit.source_file, &mut class_names);
        modules::collect_method_names(&unit.source_file, &mut method_names);
        enums.extend(modules::collect_enum_categories(&unit.source_file));
        existing_values.extend(modules::collect_top_level_value_names(&unit.source_file));
        compile_time_names.extend(modules::collect_compile_time_names(&unit.source_file));
    }
    // Every module is loaded after the modules it depends on, so the exports
    // of a dependency are already known when its importer is analysed.
    let mut module_exports: HashMap<PathBuf, modules::ModuleExports> = HashMap::new();
    for unit in &loaded {
        let exports = modules::collect_module_exports(&unit.source_file, &|source| {
            let base = unit.path.parent().unwrap_or(Path::new("."));
            resolve_module_path(base, source)
                .and_then(|dependency| module_exports.get(&dependency).cloned())
        });
        module_exports.insert(unit.path.clone(), exports);
    }
    let ops = operators_enabled(&used_names)
        || loaded
            .iter()
            .any(|unit| imports_operator_module(&unit.source_file));
    let mut runtime = runtime::Runtime::new(&used_names);
    let mut binding_names = used_names.clone();
    binding_names.extend(runtime.allocated_names().cloned());
    let process_bindings = ProcessBindings::new(&binding_names);
    let path_vars: HashMap<PathBuf, String> = loaded
        .iter()
        .enumerate()
        .map(|(index, unit)| (unit.path.clone(), format!("__tsp_module_{index}")))
        .collect();

    let mut bodies = String::new();
    for unit in &loaded {
        let module_var = path_vars[&unit.path].clone();
        let mut imports = HashMap::new();
        let mut import_exports = HashMap::new();
        for source in relative_sources(&unit.source_file) {
            if let Some(dep) =
                resolve_module_path(unit.path.parent().unwrap_or(Path::new(".")), &source)
            {
                if let Some(var) = path_vars.get(&dep) {
                    imports.insert(source.clone(), var.clone());
                }
                if let Some(exports) = module_exports.get(&dep) {
                    import_exports.insert(source.clone(), exports.clone());
                }
            }
        }
        // A module that only declares macros, types and other compile-time
        // entities has no runtime representation, so importing from it must not
        // initialize it at runtime.
        let compile_time_only = module_exports
            .get(&unit.path)
            .is_some_and(|exports| exports.body_is_compile_time_only);
        let emitter = emit::Emitter::new(
            runtime,
            used_names.clone(),
            interfaces.clone(),
            interface_names.clone(),
            class_names.clone(),
            method_names.clone(),
            enums.clone(),
            existing_values.clone(),
            compile_time_names.clone(),
            ops,
            process_bindings.clone(),
            Some(emit::BundleContext {
                module_var,
                imports,
                import_exports,
                exports: Vec::new(),
            }),
        );
        let mut emitter = emitter;
        emitter.register_overloads(&unit.source_file);
        emitter.emit_statements(&unit.source_file.statements);
        let (body, diagnostics, next_runtime) = emitter.finish();
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        runtime = next_runtime;
        if compile_time_only {
            continue;
        }
        bodies.push_str(&body);
    }

    let needs_process_prelude = loaded
        .iter()
        .any(|unit| source_file_imports_process(&unit.source_file));
    let mut output = String::new();
    if needs_process_prelude {
        output.push_str(&prelude(&process_bindings));
        output.push_str("\n\n");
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
    target: tsp::CompilationTarget,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut Vec<LoadedModule>,
) -> Result<(), Vec<Diagnostic>> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical.clone()) {
        return Ok(());
    }
    let source_file = tsp::expand_project_with_target(".", path, target)?;
    let base = canonical.parent().unwrap_or(Path::new(".")).to_path_buf();
    for source in relative_sources(&source_file) {
        let Some(dep) = resolve_module_path(&base, &source) else {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to resolve module {source} from {}", path.display()),
            )]);
        };
        load_module_graph(&dep, target, visited, out)?;
    }
    out.push(LoadedModule {
        path: canonical,
        source_file,
    });
    Ok(())
}

fn load_expanded_module_graph(
    path: &Path,
    expanded: &tsp::ExpandedProject,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut Vec<LoadedModule>,
) -> Result<(), Vec<Diagnostic>> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical.clone()) {
        return Ok(());
    }
    let Some(source_file) = expanded.get(path) else {
        return Err(vec![Diagnostic::error_with_code(
            Span::empty(0),
            "project-load",
            format!(
                "module `{}` was not expanded by the frontend check pipeline",
                path.display()
            ),
        )]);
    };
    let source_file = source_file.clone();
    let base = canonical.parent().unwrap_or(Path::new(".")).to_path_buf();
    for source in relative_sources(&source_file) {
        let Some(dep) = resolve_module_path(&base, &source) else {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to resolve module {source} from {}", path.display()),
            )]);
        };
        load_expanded_module_graph(&dep, expanded, visited, out)?;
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
    collect_dynamic_import_sources(&source_file.statements, &mut out);
    out.dedup();
    out
}

/// Collects relative specifiers from literal `import("...")` expressions so
/// dynamic-only modules are loaded and bundled like static dependencies.
/// Non-literal arguments are left for the emitter to diagnose.
fn collect_dynamic_import_sources(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        collect_dynamic_import_from_statement(statement, out);
    }
}

fn collect_dynamic_import_from_block(block: &tsp::ast::BlockStatement, out: &mut Vec<String>) {
    collect_dynamic_import_sources(&block.statements, out);
}

fn collect_dynamic_import_from_parameters(
    parameters: &[tsp::ast::Parameter],
    out: &mut Vec<String>,
) {
    for parameter in parameters {
        if let Some(default) = &parameter.default_value {
            collect_dynamic_import_from_expression(default, out);
        }
    }
}

fn collect_dynamic_import_from_class_members(
    members: &[tsp::ast::ClassMember],
    out: &mut Vec<String>,
) {
    for member in members {
        match &member.kind {
            tsp::ast::ClassMemberKind::Field(field) => {
                if let Some(initializer) = &field.initializer {
                    collect_dynamic_import_from_expression(initializer, out);
                }
            }
            tsp::ast::ClassMemberKind::Method(method) => {
                collect_dynamic_import_from_parameters(&method.parameters, out);
                collect_dynamic_import_from_block(&method.body, out);
            }
            tsp::ast::ClassMemberKind::Getter(accessor)
            | tsp::ast::ClassMemberKind::Setter(accessor) => {
                collect_dynamic_import_from_parameters(&accessor.parameters, out);
                if let Some(body) = &accessor.body {
                    collect_dynamic_import_from_block(body, out);
                }
            }
            tsp::ast::ClassMemberKind::Constructor(constructor) => {
                collect_dynamic_import_from_parameters(&constructor.parameters, out);
                collect_dynamic_import_from_block(&constructor.body, out);
            }
            tsp::ast::ClassMemberKind::StaticBlock(block) => {
                collect_dynamic_import_from_block(&block.body, out);
            }
            tsp::ast::ClassMemberKind::IndexSignature(_) => {}
        }
    }
}

fn collect_dynamic_import_from_for_each(
    binding: &tsp::ast::ForEachBinding,
    expression: &tsp::ast::Expression,
    body: &Statement,
    out: &mut Vec<String>,
) {
    match binding {
        tsp::ast::ForEachBinding::Variable(variable) => {
            for declaration in &variable.declarations {
                if let Some(initializer) = &declaration.initializer {
                    collect_dynamic_import_from_expression(initializer, out);
                }
            }
        }
        tsp::ast::ForEachBinding::Expression(binding_expression) => {
            collect_dynamic_import_from_expression(binding_expression, out);
        }
    }
    collect_dynamic_import_from_expression(expression, out);
    collect_dynamic_import_from_statement(body, out);
}

fn collect_dynamic_import_from_statement(statement: &Statement, out: &mut Vec<String>) {
    use tsp::ast::StatementKind;
    match &statement.kind {
        StatementKind::Function(function) => {
            collect_dynamic_import_from_parameters(&function.parameters, out);
            collect_dynamic_import_from_block(&function.body, out);
        }
        StatementKind::Class(class) => {
            collect_dynamic_import_from_class_members(&class.members, out);
        }
        StatementKind::Enum(enumeration) => {
            for member in &enumeration.members {
                if let Some(initializer) = &member.initializer {
                    collect_dynamic_import_from_expression(initializer, out);
                }
            }
        }
        StatementKind::Namespace(namespace) => {
            collect_dynamic_import_sources(&namespace.body, out);
        }
        StatementKind::DeclareGlobal(global) => {
            collect_dynamic_import_sources(&global.body, out);
        }
        StatementKind::Variable(variable) => {
            for declaration in &variable.declarations {
                if let Some(initializer) = &declaration.initializer {
                    collect_dynamic_import_from_expression(initializer, out);
                }
            }
        }
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &return_statement.argument {
                collect_dynamic_import_from_expression(argument, out);
            }
        }
        StatementKind::If(if_statement) => {
            collect_dynamic_import_from_expression(&if_statement.condition, out);
            collect_dynamic_import_from_statement(&if_statement.then_branch, out);
            if let Some(else_branch) = &if_statement.else_branch {
                collect_dynamic_import_from_statement(else_branch, out);
            }
        }
        StatementKind::While(while_statement) => {
            collect_dynamic_import_from_expression(&while_statement.condition, out);
            collect_dynamic_import_from_statement(&while_statement.body, out);
        }
        StatementKind::DoWhile(do_while) => {
            collect_dynamic_import_from_expression(&do_while.condition, out);
            collect_dynamic_import_from_statement(&do_while.body, out);
        }
        StatementKind::For(for_statement) => {
            match &for_statement.initializer {
                Some(tsp::ast::ForInitializer::Variable(variable)) => {
                    for declaration in &variable.declarations {
                        if let Some(initializer) = &declaration.initializer {
                            collect_dynamic_import_from_expression(initializer, out);
                        }
                    }
                }
                Some(tsp::ast::ForInitializer::Expression(expression)) => {
                    collect_dynamic_import_from_expression(expression, out);
                }
                None => {}
            }
            if let Some(condition) = &for_statement.condition {
                collect_dynamic_import_from_expression(condition, out);
            }
            if let Some(update) = &for_statement.update {
                collect_dynamic_import_from_expression(update, out);
            }
            collect_dynamic_import_from_statement(&for_statement.body, out);
        }
        StatementKind::ForIn(for_in) => {
            collect_dynamic_import_from_for_each(
                &for_in.binding,
                &for_in.expression,
                &for_in.body,
                out,
            );
        }
        StatementKind::ForOf(for_of) => {
            collect_dynamic_import_from_for_each(
                &for_of.binding,
                &for_of.expression,
                &for_of.body,
                out,
            );
        }
        StatementKind::Try(try_statement) => {
            collect_dynamic_import_from_block(&try_statement.body, out);
            for clause in &try_statement.catch_clauses {
                if let Some(parameter) = &clause.parameter {
                    if let Some(guard) = &parameter.guard {
                        collect_dynamic_import_from_expression(guard, out);
                    }
                }
                collect_dynamic_import_from_block(&clause.body, out);
            }
            if let Some(finally_body) = &try_statement.finally_body {
                collect_dynamic_import_from_block(finally_body, out);
            }
        }
        StatementKind::Using(using) => {
            for declaration in &using.declarations {
                collect_dynamic_import_from_expression(&declaration.initializer, out);
            }
        }
        StatementKind::Block(block) => collect_dynamic_import_from_block(block, out),
        StatementKind::Expression(expression_statement) => {
            collect_dynamic_import_from_expression(&expression_statement.expression, out);
        }
        StatementKind::Export(export) => match &export.kind {
            tsp::ast::ExportKind::Declaration(inner)
            | tsp::ast::ExportKind::DefaultDeclaration(inner) => {
                collect_dynamic_import_from_statement(inner, out);
            }
            tsp::ast::ExportKind::DefaultExpression(expression) => {
                collect_dynamic_import_from_expression(expression, out);
            }
            tsp::ast::ExportKind::Named { .. } | tsp::ast::ExportKind::All { .. } => {}
        },
        StatementKind::Import(_)
        | StatementKind::Interface(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Annotation(_)
        | StatementKind::Macro(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Empty => {}
    }
}

fn collect_dynamic_import_from_arguments(
    arguments: &[tsp::ast::CallArgument],
    out: &mut Vec<String>,
) {
    for argument in arguments {
        match argument {
            tsp::ast::CallArgument::Expression(expression) => {
                collect_dynamic_import_from_expression(expression, out);
            }
            tsp::ast::CallArgument::Spread(spread) => {
                collect_dynamic_import_from_expression(&spread.argument, out);
            }
        }
    }
}

fn collect_dynamic_import_from_expression(
    expression: &tsp::ast::Expression,
    out: &mut Vec<String>,
) {
    use tsp::ast::ExpressionKind;
    match &expression.kind {
        ExpressionKind::Import(import) => {
            if let Some(source) = static_string_expression(&import.argument) {
                if source.starts_with('.') && !out.contains(&source) {
                    out.push(source);
                }
            }
            collect_dynamic_import_from_expression(&import.argument, out);
        }
        ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                match element {
                    tsp::ast::ArrayElement::Expression(element) => {
                        collect_dynamic_import_from_expression(element, out);
                    }
                    tsp::ast::ArrayElement::Spread(spread) => {
                        collect_dynamic_import_from_expression(&spread.argument, out);
                    }
                    tsp::ast::ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Parenthesized(inner) => {
            collect_dynamic_import_from_expression(inner, out);
        }
        ExpressionKind::Unary { operand, .. } | ExpressionKind::Update { operand, .. } => {
            collect_dynamic_import_from_expression(operand, out);
        }
        ExpressionKind::Binary { left, right, .. } => {
            collect_dynamic_import_from_expression(left, out);
            collect_dynamic_import_from_expression(right, out);
        }
        ExpressionKind::InstanceOf { value, .. } => {
            collect_dynamic_import_from_expression(value, out);
        }
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            collect_dynamic_import_from_expression(condition, out);
            collect_dynamic_import_from_expression(when_true, out);
            collect_dynamic_import_from_expression(when_false, out);
        }
        ExpressionKind::Assignment { target, value, .. } => {
            collect_dynamic_import_from_expression(target, out);
            collect_dynamic_import_from_expression(value, out);
        }
        ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            collect_dynamic_import_from_expression(callee, out);
            collect_dynamic_import_from_arguments(arguments, out);
            if let Some(trailing) = trailing_closure {
                collect_dynamic_import_from_parameters(&trailing.parameters, out);
                match &trailing.body {
                    tsp::ast::ArrowFunctionBody::Block(block) => {
                        collect_dynamic_import_from_block(block, out)
                    }
                    tsp::ast::ArrowFunctionBody::Expression(expression) => {
                        collect_dynamic_import_from_expression(expression, out)
                    }
                }
            }
        }
        ExpressionKind::Member { object, .. } | ExpressionKind::Index { object, .. } => {
            collect_dynamic_import_from_expression(object, out);
            if let ExpressionKind::Index { index, .. } = &expression.kind {
                collect_dynamic_import_from_expression(index, out);
            }
        }
        ExpressionKind::New {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            collect_dynamic_import_from_expression(callee, out);
            collect_dynamic_import_from_arguments(arguments, out);
            if let Some(trailing) = trailing_closure {
                collect_dynamic_import_from_parameters(&trailing.parameters, out);
                match &trailing.body {
                    tsp::ast::ArrowFunctionBody::Block(block) => {
                        collect_dynamic_import_from_block(block, out)
                    }
                    tsp::ast::ArrowFunctionBody::Expression(expression) => {
                        collect_dynamic_import_from_expression(expression, out)
                    }
                }
            }
        }
        ExpressionKind::Await(inner) => collect_dynamic_import_from_expression(inner, out),
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &yield_expression.argument {
                collect_dynamic_import_from_expression(argument, out);
            }
        }
        ExpressionKind::Arrow(arrow) => {
            collect_dynamic_import_from_parameters(&arrow.parameters, out);
            match &arrow.body {
                tsp::ast::ArrowFunctionBody::Block(block) => {
                    collect_dynamic_import_from_block(block, out)
                }
                tsp::ast::ArrowFunctionBody::Expression(expression) => {
                    collect_dynamic_import_from_expression(expression, out)
                }
            }
        }
        ExpressionKind::Function(function) => {
            collect_dynamic_import_from_parameters(&function.parameters, out);
            collect_dynamic_import_from_block(&function.body, out);
        }
        ExpressionKind::Class(class) => {
            if let Some(tsp::ast::ClassHeritage::Expression(expression)) = &class.extends {
                collect_dynamic_import_from_expression(expression, out);
            }
            collect_dynamic_import_from_class_members(&class.members, out);
        }
        ExpressionKind::As { expression, .. } => {
            collect_dynamic_import_from_expression(expression, out);
        }
        ExpressionKind::Match(match_expression) => {
            collect_dynamic_import_from_expression(&match_expression.subject, out);
            for arm in &match_expression.arms {
                if let Some(guard) = &arm.guard {
                    collect_dynamic_import_from_expression(guard, out);
                }
                match &arm.body {
                    tsp::ast::MatchArmBody::Expression(expression) => {
                        collect_dynamic_import_from_expression(expression, out);
                    }
                    tsp::ast::MatchArmBody::Block(block) => {
                        collect_dynamic_import_from_block(block, out)
                    }
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &template.expressions {
                collect_dynamic_import_from_expression(expression, out);
            }
        }
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super
        | ExpressionKind::Quote(_)
        | ExpressionKind::Annotation(_) => {}
    }
}

fn static_string_expression(expression: &tsp::ast::Expression) -> Option<String> {
    use tsp::ast::{BinaryOperator, ExpressionKind};

    match &expression.kind {
        ExpressionKind::StringLiteral(literal) => Some(literal.value.clone()),
        ExpressionKind::Parenthesized(inner)
        | ExpressionKind::As {
            expression: inner, ..
        } => static_string_expression(inner),
        ExpressionKind::Binary {
            left,
            operator: BinaryOperator::Add,
            right,
        } => Some(format!(
            "{}{}",
            static_string_expression(left)?,
            static_string_expression(right)?
        )),
        ExpressionKind::Template(template) if template.expressions.is_empty() => Some(
            template
                .quasis
                .iter()
                .map(|quasi| quasi.raw.as_str())
                .collect(),
        ),
        _ => None,
    }
}

fn emit_source_file(source_file: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    let used_names = names::NameCollector::collect(source_file);
    let interfaces = modules::InterfaceDefaults::collect(source_file);
    let mut interface_names = BTreeSet::new();
    modules::collect_interface_names(source_file, &mut interface_names);
    let mut class_names = BTreeSet::new();
    modules::collect_class_names(source_file, &mut class_names);
    let mut method_names = BTreeSet::new();
    modules::collect_method_names(source_file, &mut method_names);
    let enums = modules::collect_enum_categories(source_file);
    let existing_values = modules::collect_top_level_value_names(source_file);
    let compile_time_names = modules::collect_compile_time_names(source_file);
    let ops = operators_enabled(&used_names);
    let runtime = runtime::Runtime::new(&used_names);
    let mut binding_names = used_names.clone();
    binding_names.extend(runtime.allocated_names().cloned());
    let process_bindings = ProcessBindings::new(&binding_names);
    let mut emitter = emit::Emitter::new(
        runtime,
        used_names.clone(),
        interfaces,
        interface_names,
        class_names,
        method_names,
        enums,
        existing_values,
        compile_time_names,
        ops,
        process_bindings.clone(),
        None,
    );
    emitter.register_overloads(source_file);
    emitter.emit_statements(&source_file.statements);
    let (body, diagnostics, runtime) = emitter.finish();

    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let mut output = String::new();
    if source_file_imports_process(source_file) {
        output.push_str(&prelude(&process_bindings));
        output.push_str("\n\n");
    }
    let runtime_code = runtime.render();
    if !runtime_code.is_empty() {
        output.push_str(&runtime_code);
    }
    output.push_str(&body);
    Ok(output)
}

/// Restores declarations inside namespaces that the core tree-shaking pass
/// dropped even though they are still referenced by surviving code.
///
/// The core pass keeps namespace members referenced through member accesses,
/// but a non-exported declaration inside a namespace that is only referenced
/// by name from another namespace member can be pruned. Re-attach such
/// declarations conservatively when their names still occur in the shaken
/// program; genuinely unreferenced members stay dropped.
fn restore_namespace_declarations(original: &SourceFile, shaken: SourceFile) -> SourceFile {
    let used_names = names::NameCollector::collect(&shaken);
    let mut restored = shaken;
    restored.statements =
        restore_top_level_statements(&original.statements, &restored.statements, &used_names);
    restored
}

fn restore_top_level_statements(
    original: &[Statement],
    shaken: &[Statement],
    used_names: &BTreeSet<String>,
) -> Vec<Statement> {
    let mut output = Vec::with_capacity(shaken.len());
    let mut shaken_index = 0usize;
    for statement in original {
        if shaken_index < shaken.len() && shaken[shaken_index].span == statement.span {
            output.push(restore_matched_statement(
                statement,
                &shaken[shaken_index],
                used_names,
            ));
            shaken_index += 1;
        }
    }
    output.extend(shaken[shaken_index..].iter().cloned());
    output
}

fn restore_namespace_statements(
    original: &[Statement],
    shaken: &[Statement],
    used_names: &BTreeSet<String>,
) -> Vec<Statement> {
    let mut output = Vec::with_capacity(shaken.len());
    let mut shaken_index = 0usize;
    for statement in original {
        if shaken_index < shaken.len() && shaken[shaken_index].span == statement.span {
            output.push(restore_matched_statement(
                statement,
                &shaken[shaken_index],
                used_names,
            ));
            shaken_index += 1;
        } else if declaration_referenced_by_shaken(statement, used_names) {
            output.push(statement.clone());
        }
    }
    output.extend(shaken[shaken_index..].iter().cloned());
    output
}

fn restore_matched_statement(
    original: &Statement,
    shaken: &Statement,
    used_names: &BTreeSet<String>,
) -> Statement {
    match (&original.kind, &shaken.kind) {
        (StatementKind::Namespace(original), StatementKind::Namespace(shaken)) => {
            let mut restored = shaken.clone();
            restored.body = restore_namespace_statements(&original.body, &shaken.body, used_names);
            Statement {
                span: shaken.span,
                kind: StatementKind::Namespace(restored),
            }
        }
        (StatementKind::Export(original_export), StatementKind::Export(shaken_export)) => {
            match (&original_export.kind, &shaken_export.kind) {
                (
                    tsp::ast::ExportKind::Declaration(original_inner),
                    tsp::ast::ExportKind::Declaration(shaken_inner),
                ) => {
                    let inner = restore_matched_statement(original_inner, shaken_inner, used_names);
                    Statement {
                        span: shaken.span,
                        kind: StatementKind::Export(tsp::ast::ExportDeclaration {
                            span: shaken_export.span,
                            kind: tsp::ast::ExportKind::Declaration(Box::new(inner)),
                        }),
                    }
                }
                _ => shaken.clone(),
            }
        }
        _ => shaken.clone(),
    }
}

fn declaration_referenced_by_shaken(statement: &Statement, used_names: &BTreeSet<String>) -> bool {
    match &statement.kind {
        StatementKind::Function(declaration) => used_names.contains(&declaration.name.name),
        StatementKind::Class(declaration) => used_names.contains(&declaration.name.name),
        StatementKind::Enum(declaration) => used_names.contains(&declaration.name.name),
        StatementKind::Namespace(declaration) => declaration
            .name
            .segments
            .first()
            .is_some_and(|segment| used_names.contains(&segment.name)),
        StatementKind::Variable(declaration) => declaration.declarations.iter().any(|declarator| {
            pattern_names(&declarator.pattern)
                .iter()
                .any(|name| used_names.contains(name))
        }),
        StatementKind::TypeAlias(declaration) => used_names.contains(&declaration.name.name),
        StatementKind::Interface(declaration) => used_names.contains(&declaration.name.name),
        _ => false,
    }
}

fn pattern_names(pattern: &tsp::ast::BindingPattern) -> Vec<String> {
    let mut names = Vec::new();
    collect_pattern_names(pattern, &mut names);
    names
}

fn collect_pattern_names(pattern: &tsp::ast::BindingPattern, names: &mut Vec<String>) {
    match pattern {
        tsp::ast::BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
        tsp::ast::BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    tsp::ast::ArrayBindingElement::Binding { pattern, .. } => {
                        collect_pattern_names(pattern, names)
                    }
                    tsp::ast::ArrayBindingElement::Rest(rest) => {
                        collect_pattern_names(&rest.pattern, names)
                    }
                    tsp::ast::ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

/// Builds the generated std/process Console and Process prelude.
fn prelude(bindings: &ProcessBindings) -> String {
    let console = &bindings.console;
    let process = &bindings.process;
    let node_process = &bindings.node_process;
    let stdout = &bindings.stdout;
    let stderr = &bindings.stderr;
    format!(
        "import {{ stdout as {stdout}, stderr as {stderr}, default as {node_process} }} from \"node:process\";\n\
         const {console} = {{\n\
         \x20 info(message) {{ {stdout}.write(message + \"\\n\"); }},\n\
         \x20 warn(message) {{ {stderr}.write(message + \"\\n\"); }},\n\
         \x20 error(message) {{ {stderr}.write(message + \"\\n\"); }},\n\
         }};\n\
         const {process} = (() => {{\n\
         \x20 const nodeProcess = {node_process};\n\
         \x20 let current;\n\
         \x20 class Process {{\n\
         \x20   static getCurrentProcess() {{ return current; }}\n\
         \x20   getArguments() {{ return nodeProcess.argv.slice(); }}\n\
         \x20   getEnvironmentVariable(name) {{\n\
         \x20     const value = nodeProcess.env[name];\n\
         \x20     return typeof value === \"string\" ? value : void 0;\n\
         \x20   }}\n\
         \x20   getCurrentWorkingDirectory() {{ return nodeProcess.cwd(); }}\n\
         \x20   exit(code) {{ nodeProcess.exit(code === void 0 ? 0 : code.toString()); }}\n\
         \x20 }}\n\
         \x20 current = new Process();\n\
         \x20 return Process;\n\
         }})();"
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

fn source_file_imports_process(source_file: &SourceFile) -> bool {
    source_file.statements.iter().any(|statement| {
        let StatementKind::Import(declaration) = &statement.kind else {
            return false;
        };
        !declaration.is_type_only
            && declaration.source.value == PROCESS_MODULE
            && (declaration.namespace_import.is_some()
                || declaration.named_imports.iter().any(|specifier| {
                    !specifier.is_type_only
                        && specifier.imported.as_identifier().is_some_and(|imported| {
                            matches!(imported.name.as_str(), "Console" | "Process")
                        })
                }))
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
