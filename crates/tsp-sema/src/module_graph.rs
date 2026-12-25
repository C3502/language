//! Module graph construction and source loading.
//!
//! The graph always loads the embedded `std` module first, then the entry
//! module and every statically imported or re-exported module in deterministic
//! breadth-first order. Standard-library specifiers resolve through
//! [`crate::stdlib`]; relative specifiers are lexically normalized against the
//! importing module's directory and tried with the five supported extensions.
//! Syntax and loading diagnostics are collected alongside immutable ASTs.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::sync::Arc;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, SourceMap, Span};
use tsp_syntax::ast::{
    Declaration, ExportDeclaration, ExportKind, ModuleItem, NamespaceDeclaration, NamespaceItem,
    SourceFile, Statement, StmtKind,
};
use tsp_syntax::parse;

use crate::stdlib::is_std_specifier;
use crate::stdlib_cache::{cached_stdlib, CachedStdlib};
use crate::target::{filter_source_file, CompilationTarget};

/// Stable identity of a loaded module.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleId(pub u32);

/// Source of module text for the module graph.
pub trait ModuleSource {
    /// Reads a module by its path. Returns `None` when the path does not exist.
    fn read_module(&self, path: &str) -> Option<String>;
}

/// In-memory module source used by tests and `analyze_file`.
#[derive(Clone, Debug, Default)]
pub struct MemoryFs {
    files: HashMap<String, String>,
}

impl MemoryFs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.files.insert(path.into(), text.into());
    }

    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.add(path, text);
        self
    }
}

impl ModuleSource for MemoryFs {
    fn read_module(&self, path: &str) -> Option<String> {
        self.files.get(path).cloned()
    }
}

/// Filesystem-backed module source used by `analyze_disk_file` and `tsp check`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiskFs;

impl DiskFs {
    pub fn new() -> Self {
        Self
    }
}

impl ModuleSource for DiskFs {
    fn read_module(&self, path: &str) -> Option<String> {
        fs::read_to_string(path).ok()
    }
}

/// One parsed module in the graph.
#[derive(Clone, Debug)]
pub struct LoadedModule {
    pub id: ModuleId,
    pub specifier: String,
    pub path: String,
    pub is_stdlib: bool,
    pub is_declaration_file: bool,
    pub source_id: SourceId,
    pub ast: Arc<SourceFile>,
}

/// The complete module graph for one analysis run.
#[derive(Clone, Debug)]
pub struct ModuleGraph {
    pub modules: Vec<LoadedModule>,
    pub entry: ModuleId,
    pub std: ModuleId,
    pub sources: SourceMap,
    pub diagnostics: DiagnosticBag,
    /// Dependency edges aligned with `modules`; each list preserves source order.
    pub dependencies: Vec<Vec<ModuleId>>,
    /// Target used to evaluate conditional compilation directives.
    pub target: CompilationTarget,
}

impl ModuleGraph {
    /// Builds a module graph starting from `entry` for the host target.
    pub fn build(entry: &str, fs: &dyn ModuleSource) -> Self {
        Self::build_with_target(entry, fs, CompilationTarget::host())
    }

    /// Builds a module graph starting from `entry` for an explicit target.
    pub fn build_with_target(
        entry: &str,
        fs: &dyn ModuleSource,
        target: CompilationTarget,
    ) -> Self {
        let mut loader = Loader::new(fs, target);
        let std_id = loader
            .load_std("std")
            .expect("the embedded `std` module is always available");
        let entry_id = if is_std_specifier(entry) {
            loader
                .load_std(entry)
                .unwrap_or_else(|| loader.load_missing_std(entry))
        } else {
            loader.load_entry(entry)
        };
        loader.discover(std_id, entry_id);
        let Loader {
            modules,
            dependencies,
            sources,
            diagnostics,
            ..
        } = loader;
        Self {
            modules,
            entry: entry_id,
            std: std_id,
            sources,
            diagnostics,
            dependencies,
            target,
        }
    }

    pub fn module(&self, id: ModuleId) -> &LoadedModule {
        &self.modules[id.0 as usize]
    }

    pub fn module_by_path(&self, path: &str) -> Option<&LoadedModule> {
        self.modules.iter().find(|module| module.path == path)
    }

    pub fn dependencies(&self, id: ModuleId) -> &[ModuleId] {
        self.dependencies
            .get(id.0 as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &LoadedModule> {
        self.modules.iter()
    }

    /// Resolves a specifier that was already recorded as an edge of `from`.
    pub fn resolve_specifier(&self, from: ModuleId, specifier: &str) -> Option<ModuleId> {
        let specifier = specifier_text(specifier);
        if is_std_specifier(specifier) {
            return self
                .modules
                .iter()
                .find(|module| module.is_stdlib && module.specifier == specifier)
                .map(|module| module.id);
        }
        if !is_relative_specifier(specifier) {
            return None;
        }
        let base = directory_of(&self.module(from).path);
        candidate_paths(base, specifier)
            .into_iter()
            .find_map(|path| {
                self.modules
                    .iter()
                    .find(|module| !module.is_stdlib && module.path == path)
                    .map(|module| module.id)
            })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub(crate) specifier: String,
    pub(crate) span: Span,
}

struct Loader<'a> {
    fs: &'a dyn ModuleSource,
    modules: Vec<LoadedModule>,
    dependencies: Vec<Vec<ModuleId>>,
    sources: SourceMap,
    diagnostics: DiagnosticBag,
    by_key: HashMap<String, ModuleId>,
    target: CompilationTarget,
    stdlib: Arc<CachedStdlib>,
    requests: Vec<Vec<Request>>,
}

impl<'a> Loader<'a> {
    fn new(fs: &'a dyn ModuleSource, target: CompilationTarget) -> Self {
        let stdlib = cached_stdlib(target);
        let sources = stdlib.sources.clone();
        Self {
            fs,
            modules: Vec::new(),
            dependencies: Vec::new(),
            sources,
            diagnostics: DiagnosticBag::new(),
            by_key: HashMap::new(),
            target,
            stdlib,
            requests: Vec::new(),
        }
    }

    fn load_std(&mut self, specifier: &str) -> Option<ModuleId> {
        let key = format!("std:{specifier}");
        if let Some(&id) = self.by_key.get(&key) {
            return Some(id);
        }
        let module = self.stdlib.module(specifier)?;
        for diagnostic in &module.diagnostics {
            self.diagnostics.push(diagnostic.clone());
        }
        let id = ModuleId(self.modules.len() as u32);
        self.modules.push(LoadedModule {
            id,
            specifier: specifier.to_string(),
            path: module.path.to_string(),
            is_stdlib: true,
            is_declaration_file: module.path.ends_with(".d.tsp"),
            source_id: module.source_id,
            ast: Arc::clone(&module.ast),
        });
        self.dependencies.push(Vec::new());
        self.requests.push(module.requests.clone());
        self.by_key.insert(key, id);
        Some(id)
    }

    fn load_entry(&mut self, entry: &str) -> ModuleId {
        match self.fs.read_module(entry) {
            Some(text) => self.intern(format!("file:{entry}"), entry, entry, text),
            None => self.load_missing(
                entry,
                format!("cannot resolve entry module `{entry}`"),
                "entry module not found",
            ),
        }
    }

    fn load_missing_std(&mut self, specifier: &str) -> ModuleId {
        self.load_missing(
            specifier,
            format!("unknown standard library module `{specifier}`"),
            "unknown standard library module",
        )
    }

    fn load_missing(&mut self, path: &str, message: String, label: &str) -> ModuleId {
        let id = self.intern(format!("file:{path}"), path, path, String::new());
        let source_id = self.modules[id.0 as usize].source_id;
        self.diagnostics
            .push(Diagnostic::error(message).with_primary(Span::empty(source_id, 0), label));
        id
    }

    fn intern(&mut self, key: String, specifier: &str, path: &str, text: String) -> ModuleId {
        if let Some(&id) = self.by_key.get(&key) {
            return id;
        }
        let source_id = self.sources.add_file(path.to_string(), text);
        let result = parse(source_id, self.sources.get(source_id).text());
        self.diagnostics.extend(result.diagnostics);
        let (ast, conditional_diagnostics) = filter_source_file(&result.file, self.target);
        self.diagnostics.extend(conditional_diagnostics);
        let requests = collect_requests(&ast);
        let id = ModuleId(self.modules.len() as u32);
        self.modules.push(LoadedModule {
            id,
            specifier: specifier.to_string(),
            path: path.to_string(),
            is_stdlib: false,
            is_declaration_file: path.ends_with(".d.tsp"),
            source_id,
            ast: Arc::new(ast),
        });
        self.dependencies.push(Vec::new());
        self.requests.push(requests);
        self.by_key.insert(key, id);
        id
    }

    fn discover(&mut self, std_id: ModuleId, entry_id: ModuleId) {
        let mut queue = VecDeque::from([std_id]);
        let mut queued = HashSet::from([std_id]);
        if queued.insert(entry_id) {
            queue.push_back(entry_id);
        }
        while let Some(id) = queue.pop_front() {
            let requests = self.requests[id.0 as usize].clone();
            for request in requests {
                let Some(target) = self.resolve_request(id, &request) else {
                    continue;
                };
                let edges = &mut self.dependencies[id.0 as usize];
                if !edges.contains(&target) {
                    edges.push(target);
                }
                if queued.insert(target) {
                    queue.push_back(target);
                }
            }
        }
    }

    fn resolve_request(&mut self, from: ModuleId, request: &Request) -> Option<ModuleId> {
        let specifier = request.specifier.as_str();
        if is_std_specifier(specifier) {
            if let Some(id) = self.load_std(specifier) {
                return Some(id);
            }
            self.diagnostics.push(
                Diagnostic::error(format!("unknown standard library module `{specifier}`"))
                    .with_primary(request.span, "unknown standard library module"),
            );
            return None;
        }
        if !is_relative_specifier(specifier) {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "cannot resolve module `{specifier}`: only relative paths and `std/*` are supported"
                ))
                .with_primary(request.span, "unsupported module specifier"),
            );
            return None;
        }
        let base = directory_of(&self.modules[from.0 as usize].path);
        for candidate in candidate_paths(base, specifier) {
            if let Some(text) = self.fs.read_module(&candidate) {
                let key = format!("file:{candidate}");
                return Some(self.intern(key, specifier, &candidate, text));
            }
        }
        self.diagnostics.push(
            Diagnostic::error(format!("cannot resolve module `{specifier}`"))
                .with_primary(request.span, "module not found"),
        );
        None
    }
}

fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

/// Strips the enclosing string-literal quotes from a raw module specifier.
pub(crate) fn specifier_text(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'"' | b'\'') && bytes[bytes.len() - 1] == bytes[0] {
        &raw[1..raw.len() - 1]
    } else {
        raw
    }
}

fn directory_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(index) => &path[..index],
        None => "",
    }
}

fn candidate_paths(base_dir: &str, specifier: &str) -> Vec<String> {
    let normalized = normalize_path(base_dir, specifier);
    vec![
        normalized.clone(),
        format!("{normalized}.tsp"),
        format!("{normalized}.d.tsp"),
        format!("{normalized}/index.tsp"),
        format!("{normalized}/index.d.tsp"),
    ]
}

fn normalize_path(base_dir: &str, specifier: &str) -> String {
    let absolute = base_dir.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for segment in base_dir.split('/').chain(specifier.split('/')) {
        match segment {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(last) if *last != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

pub(crate) fn collect_requests(ast: &SourceFile) -> Vec<Request> {
    let mut requests = Vec::new();
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) => {
                push_request(&mut requests, &declaration.source, declaration.span);
            }
            ModuleItem::Export(declaration) => {
                collect_export_request(declaration, &mut requests);
            }
            ModuleItem::ExportDefault(_) => {}
            ModuleItem::Statement(statement) => {
                collect_statement_requests(statement, &mut requests);
            }
        }
    }
    requests
}

fn push_request(requests: &mut Vec<Request>, source: &str, span: Span) {
    requests.push(Request {
        specifier: specifier_text(source).to_string(),
        span,
    });
}

fn collect_export_request(declaration: &ExportDeclaration, requests: &mut Vec<Request>) {
    match &declaration.kind {
        ExportKind::Named(_, Some(source)) | ExportKind::All(_, source) => {
            push_request(requests, source, declaration.span);
        }
        ExportKind::Named(_, None) => {}
    }
}

fn collect_statement_requests(statement: &Statement, requests: &mut Vec<Request>) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    match declaration.as_ref() {
        Declaration::Namespace(namespace) => collect_namespace_requests(namespace, requests),
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement_requests(statement, requests);
            }
        }
        _ => {}
    }
}

fn collect_namespace_requests(namespace: &NamespaceDeclaration, requests: &mut Vec<Request>) {
    for item in &namespace.items {
        match item {
            NamespaceItem::Import(declaration) => {
                push_request(requests, &declaration.source, declaration.span);
            }
            NamespaceItem::Export(declaration) => {
                collect_export_request(declaration, requests);
            }
            NamespaceItem::Statement(statement) => {
                collect_statement_requests(statement, requests);
            }
        }
    }
}
