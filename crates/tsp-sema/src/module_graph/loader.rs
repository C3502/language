use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceMap, Span};
use tsp_pkg::{canonicalize_path, directory_of, is_relative_specifier, normalize_path};
use tsp_syntax::ast::{
    Annotation, Declaration, Expr, ExprKind, LiteralKind, ModuleItem, QualifiedName, SourceFile,
    StmtKind,
};
use tsp_syntax::{parse, parse_declaration};

use super::paths::specifier_text;
use super::{LinkMode, LoadedModule, ModuleId, ModuleSource};
use crate::model::walk::{walk_source_file, AstVisitor};
use crate::package::{module_key, PackageGraph, PackageIdentity};
use crate::stdlib::is_std_specifier;
use crate::stdlib_cache::{cached_stdlib_for, CachedStdlib};
use crate::target::{
    filter_declaration_file_with_inactive, filter_source_file_with_inactive, CompilationTarget,
};

/// Distinguishes the kinds of module edges recorded for a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestKind {
    /// An ordinary ESM import, re-export, dynamic `import()`, or `typeof import`.
    Import,
    /// An explicit `@Implementation("<path>")` link from a `.d.tsp` file.
    Implementation,
    /// The implicit same-directory same-stem `foo.d.tsp` ↔ `foo.tsp` link.
    DefaultImplementation,
}

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub(crate) specifier: String,
    pub(crate) span: Span,
    pub(crate) kind: RequestKind,
}

pub(super) struct Loader<'a> {
    fs: &'a dyn ModuleSource,
    pub(super) package_graph: PackageGraph,
    pub(super) modules: Vec<LoadedModule>,
    pub(super) dependencies: Vec<Vec<ModuleId>>,
    pub(super) sources: SourceMap,
    pub(super) diagnostics: DiagnosticBag,
    pub(super) by_key: HashMap<String, ModuleId>,
    target: CompilationTarget,
    link_mode: LinkMode,
    stdlib: Arc<CachedStdlib>,
    requests: Vec<Vec<Request>>,
    /// Modules whose request list grew after they were first interned.
    revisit: Vec<ModuleId>,
}

impl<'a> Loader<'a> {
    pub(super) fn new(
        fs: &'a dyn ModuleSource,
        target: CompilationTarget,
        package_graph: PackageGraph,
        link_mode: LinkMode,
    ) -> Self {
        let stdlib = cached_stdlib_for(target, fs);
        let sources = stdlib.sources.clone();
        Self {
            fs,
            package_graph,
            modules: Vec::new(),
            dependencies: Vec::new(),
            sources,
            diagnostics: DiagnosticBag::new(),
            by_key: HashMap::new(),
            target,
            link_mode,
            stdlib,
            requests: Vec::new(),
            revisit: Vec::new(),
        }
    }

    pub(super) fn report_package_errors(&mut self, entry: ModuleId) {
        if self.package_graph.errors.is_empty() {
            self.revisit.clear();
            return;
        }
        let source_id = self.modules[entry.0 as usize].source_id;
        let errors = self.package_graph.errors.clone();
        for error in errors {
            self.diagnostics.push(
                Diagnostic::error(error.message)
                    .with_primary(Span::empty(source_id, 0), error.label),
            );
        }
    }

    pub(super) fn load_std(&mut self, specifier: &str) -> Option<ModuleId> {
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
            inactive_regions: module.inactive_regions.clone(),
            package: None,
            implementation_source_path: None,
        });
        self.dependencies.push(Vec::new());
        self.requests.push(module.requests.clone());
        self.by_key.insert(key, id);
        Some(id)
    }

    pub(super) fn load_entry(&mut self, entry: &str) -> ModuleId {
        let path = canonicalize_path(entry);
        let text = self
            .fs
            .read_module(entry)
            .or_else(|| self.fs.read_module(&path));
        match text {
            Some(text) => {
                let identity = self.package_graph.identity_for_path(&path);
                let key = module_key(identity.as_ref(), &path);
                self.intern(key, entry, &path, text, identity, None)
            }
            None => self.load_missing(
                &path,
                format!("cannot resolve entry module `{entry}`"),
                "entry module not found",
            ),
        }
    }

    pub(super) fn load_missing_std(&mut self, specifier: &str) -> ModuleId {
        self.load_missing(
            specifier,
            format!("unknown standard library module `{specifier}`"),
            "unknown standard library module",
        )
    }

    fn load_missing(&mut self, path: &str, message: String, label: &str) -> ModuleId {
        let path = canonicalize_path(path);
        let id = self.intern(
            format!("file:{path}"),
            &path,
            &path,
            String::new(),
            None,
            None,
        );
        let source_id = self.modules[id.0 as usize].source_id;
        self.diagnostics
            .push(Diagnostic::error(message).with_primary(Span::empty(source_id, 0), label));
        id
    }

    fn intern(
        &mut self,
        key: String,
        specifier: &str,
        path: &str,
        text: String,
        package: Option<PackageIdentity>,
        implementation_source_path: Option<String>,
    ) -> ModuleId {
        if let Some(&id) = self.by_key.get(&key) {
            // The module may first have been loaded directly (for example via
            // a relative import) and only later discovered as the `types` layer
            // of a layered `exports` entry. Upgrade it in place so the paired
            // `source` participates in the implementation link.
            if let Some(source_path) = implementation_source_path {
                if self.modules[id.0 as usize]
                    .implementation_source_path
                    .is_none()
                {
                    self.modules[id.0 as usize].implementation_source_path =
                        Some(source_path.clone());
                    if self.link_mode == LinkMode::FullImplementation {
                        let source_id = self.modules[id.0 as usize].source_id;
                        self.requests[id.0 as usize].push(Request {
                            specifier: source_path,
                            span: Span::empty(source_id, 0),
                            kind: RequestKind::DefaultImplementation,
                        });
                        self.revisit.push(id);
                    }
                }
            }
            return id;
        }
        let source_id = self.sources.add_file(path.to_string(), text);
        let source_text = self.sources.get(source_id).text();
        let is_declaration_file = path.ends_with(".d.tsp");
        let result = if is_declaration_file {
            parse_declaration(source_id, source_text)
        } else {
            parse(source_id, source_text)
        };
        self.diagnostics.extend(result.diagnostics);
        let (ast, conditional_diagnostics, inactive_regions) = if is_declaration_file {
            filter_declaration_file_with_inactive(&result.file, self.target)
        } else {
            filter_source_file_with_inactive(&result.file, self.target)
        };
        self.diagnostics.extend(conditional_diagnostics);
        let mut requests = collect_requests(&ast);
        // Contract-only mode keeps the declaration layer self-contained: the
        // backing `.tsp` modules are never requested, read, parsed, or
        // type-checked. `implementation_source_path` metadata is still kept.
        if is_declaration_file && self.link_mode == LinkMode::FullImplementation {
            collect_implementation_requests(&ast, &mut requests);
            if let Some(source_path) = &implementation_source_path {
                requests.push(Request {
                    specifier: source_path.clone(),
                    span: Span::empty(source_id, 0),
                    kind: RequestKind::DefaultImplementation,
                });
            } else if let Some(stem) = path.strip_suffix(".d.tsp") {
                let sibling = format!("{stem}.tsp");
                if self.fs.read_module(&sibling).is_some() {
                    requests.push(Request {
                        specifier: sibling,
                        span: Span::empty(source_id, 0),
                        kind: RequestKind::DefaultImplementation,
                    });
                }
            }
        }
        let id = ModuleId(self.modules.len() as u32);
        self.modules.push(LoadedModule {
            id,
            specifier: specifier.to_string(),
            path: path.to_string(),
            is_stdlib: false,
            is_declaration_file,
            source_id,
            ast: Arc::new(ast),
            inactive_regions,
            package,
            implementation_source_path,
        });
        self.dependencies.push(Vec::new());
        self.requests.push(requests);
        self.by_key.insert(key, id);
        id
    }

    pub(super) fn discover(&mut self, std_id: ModuleId, entry_id: ModuleId) {
        let mut queue = VecDeque::new();
        queue.push_back(std_id);
        if entry_id != std_id {
            queue.push_back(entry_id);
        }
        let mut next_request: Vec<usize> = vec![0; self.modules.len()];
        while let Some(id) = queue.pop_front() {
            loop {
                next_request.resize(self.modules.len(), 0);
                let index = next_request[id.0 as usize];
                let Some(request) = self.requests[id.0 as usize].get(index).cloned() else {
                    break;
                };
                next_request[id.0 as usize] = index + 1;
                if let Some(target) = self.resolve_request(id, &request) {
                    let edges = &mut self.dependencies[id.0 as usize];
                    if !edges.contains(&target) {
                        edges.push(target);
                    }
                    next_request.resize(self.modules.len(), 0);
                    if next_request[target.0 as usize] < self.requests[target.0 as usize].len() {
                        queue.push_back(target);
                    }
                }
                for revisited in self.revisit.drain(..) {
                    queue.push_back(revisited);
                }
            }
            for revisited in self.revisit.drain(..) {
                queue.push_back(revisited);
            }
        }
    }

    fn resolve_request(&mut self, from: ModuleId, request: &Request) -> Option<ModuleId> {
        match request.kind {
            RequestKind::Import => self.resolve_import_request(from, request),
            // Contract-only mode never creates implementation requests; keep
            // the loader defensive in case a request list is reused.
            RequestKind::Implementation | RequestKind::DefaultImplementation
                if self.link_mode == LinkMode::ContractOnly =>
            {
                None
            }
            RequestKind::Implementation => self.resolve_implementation_request(from, request),
            RequestKind::DefaultImplementation => {
                self.resolve_default_implementation_request(from, request)
            }
        }
    }

    fn resolve_import_request(&mut self, from: ModuleId, request: &Request) -> Option<ModuleId> {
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
        let from_path = self.modules[from.0 as usize].path.clone();
        match self.package_graph.resolve_specifier(&from_path, specifier) {
            Ok(resolved) => self.load_resolved(specifier, request.span, &resolved),
            Err(error) => {
                self.diagnostics
                    .push(Diagnostic::error(error.message).with_primary(request.span, error.label));
                None
            }
        }
    }

    fn load_resolved(
        &mut self,
        specifier: &str,
        span: Span,
        resolved: &crate::package::ResolvedSpecifier,
    ) -> Option<ModuleId> {
        for candidate in &resolved.candidates {
            let path = canonicalize_path(candidate);
            if let Some(text) = self.fs.read_module(&path) {
                let identity = self.package_graph.identity_for_path(&path);
                let key = module_key(identity.as_ref(), &path);
                return Some(self.intern(
                    key,
                    specifier,
                    &path,
                    text,
                    identity,
                    resolved.implementation_source.clone(),
                ));
            }
        }
        self.diagnostics.push(
            Diagnostic::error(format!("cannot resolve module `{specifier}`"))
                .with_primary(span, "module not found"),
        );
        None
    }

    fn load_implementation_path(&mut self, candidate: &str) -> Option<ModuleId> {
        let candidate = canonicalize_path(candidate);
        let identity = self.package_graph.identity_for_path(&candidate);
        let key = module_key(identity.as_ref(), &candidate);
        if let Some(&id) = self.by_key.get(&key) {
            return Some(id);
        }
        let text = self.fs.read_module(&candidate)?;
        Some(self.intern(key, &candidate, &candidate, text, identity, None))
    }

    fn resolve_implementation_request(
        &mut self,
        from: ModuleId,
        request: &Request,
    ) -> Option<ModuleId> {
        let specifier = request.specifier.as_str();
        if !is_relative_specifier(specifier) {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "@Implementation path `{specifier}` must be a relative path to a `.tsp` implementation module"
                ))
                .with_primary(request.span, "invalid implementation module path"),
            );
            return None;
        }
        let base = directory_of(&self.modules[from.0 as usize].path);
        let target = normalize_path(&base, specifier);
        if target.ends_with(".d.tsp") {
            self.diagnostics.push(
                Diagnostic::error(format!(
                    "@Implementation path `{specifier}` must point to a `.tsp` implementation module, not a declaration file"
                ))
                .with_primary(request.span, "not an implementation module"),
            );
            return None;
        }
        let candidates = if target.ends_with(".tsp") {
            vec![target]
        } else {
            vec![format!("{target}.tsp")]
        };
        for candidate in candidates {
            if let Some(id) = self.load_implementation_path(&candidate) {
                return Some(id);
            }
        }
        self.diagnostics.push(
            Diagnostic::warning(format!(
                "cannot resolve implementation module `{specifier}` referenced by `@Implementation`"
            ))
            .with_primary(request.span, "implementation module not found"),
        );
        None
    }

    fn resolve_default_implementation_request(
        &mut self,
        _from: ModuleId,
        request: &Request,
    ) -> Option<ModuleId> {
        self.load_implementation_path(&request.specifier)
    }
}

pub(crate) fn collect_requests(ast: &SourceFile) -> Vec<Request> {
    struct RequestCollector {
        requests: Vec<Request>,
    }

    impl AstVisitor for RequestCollector {
        fn module_request(&mut self, source: &str, span: Span) {
            push_request(&mut self.requests, source, span);
        }
    }

    let mut collector = RequestCollector {
        requests: Vec::new(),
    };
    walk_source_file(&mut collector, ast);
    collector.requests
}

fn push_request(requests: &mut Vec<Request>, source: &str, span: Span) {
    requests.push(Request {
        specifier: specifier_text(source).to_string(),
        span,
        kind: RequestKind::Import,
    });
}

/// Collects explicit `@Implementation("<path>")` links from a `.d.tsp` file.
///
/// Only string-literal paths are turned into module requests here; argument
/// shape and target diagnostics are produced by the semantic link checker.
fn collect_implementation_requests(ast: &SourceFile, requests: &mut Vec<Request>) {
    let alias = ImplementationAlias::from_items(&ast.items);
    let mut seen = HashSet::new();
    for item in &ast.items {
        let annotations: Vec<&Annotation> = match item {
            ModuleItem::Statement(statement) => {
                let mut annotations: Vec<&Annotation> = statement.annotations.iter().collect();
                if let StmtKind::Decl(declaration) = &statement.kind {
                    annotations.extend(declaration_annotations(declaration));
                }
                annotations
            }
            ModuleItem::ExportDefault(default) => default.annotations.iter().collect(),
            ModuleItem::Import(import) => import.annotations.iter().collect(),
            ModuleItem::Export(export) => export.annotations.iter().collect(),
        };
        for annotation in annotations {
            if !alias.matches(&annotation.name) {
                continue;
            }
            let Some(arguments) = &annotation.arguments else {
                continue;
            };
            let Some(first) = arguments.first() else {
                continue;
            };
            if first.is_spread() {
                continue;
            }
            let Some(first_expr) = first.as_expr() else {
                continue;
            };
            let Some(raw) = string_literal(first_expr) else {
                continue;
            };
            let path = tsp_syntax::decode_string_literal(raw);
            if !seen.insert(path.clone()) {
                continue;
            }
            requests.push(Request {
                specifier: path,
                span: first_expr.span,
                kind: RequestKind::Implementation,
            });
        }
    }
}

fn declaration_annotations(declaration: &Declaration) -> &[Annotation] {
    match declaration {
        Declaration::Class(declaration) => &declaration.annotations,
        Declaration::Interface(declaration) => &declaration.annotations,
        Declaration::Effect(declaration) => &declaration.annotations,
        Declaration::Enum(declaration) => &declaration.annotations,
        Declaration::TypeBlock(declaration) => &declaration.annotations,
        Declaration::Function(declaration) => &declaration.annotations,
        Declaration::Namespace(declaration) => &declaration.annotations,
        Declaration::Annotation(declaration) => &declaration.annotations,
        Declaration::Macro(declaration) => &declaration.annotations,
        Declaration::DeclareGlobal(_) => &[],
    }
}

fn string_literal(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Literal(literal) => match &literal.kind {
            LiteralKind::String(raw) => Some(raw.as_str()),
            _ => None,
        },
        ExprKind::Paren(inner) => string_literal(inner),
        _ => None,
    }
}

/// Syntactic recognition of `@Implementation` (including imported aliases)
/// before name resolution has run.
struct ImplementationAlias {
    named: HashSet<String>,
    namespaces: HashSet<String>,
}

impl ImplementationAlias {
    fn from_items(items: &[ModuleItem]) -> Self {
        let mut named = HashSet::new();
        let mut namespaces = HashSet::new();
        for item in items {
            let ModuleItem::Import(import) = item else {
                continue;
            };
            if specifier_text(&import.source) != "std" {
                continue;
            }
            let Some(clause) = &import.clause else {
                continue;
            };
            if let Some(default) = &clause.default {
                namespaces.insert(default.name.clone());
            }
            if let Some(namespace) = &clause.namespace {
                namespaces.insert(namespace.name.clone());
            }
            if let Some(specifiers) = &clause.named {
                for specifier in specifiers {
                    if specifier.name.name == "Implementation" {
                        let local = specifier.alias.as_ref().map_or_else(
                            || specifier.name.name.clone(),
                            |alias| alias.name.clone(),
                        );
                        named.insert(local);
                    }
                }
            }
        }
        Self { named, namespaces }
    }

    fn matches(&self, name: &QualifiedName) -> bool {
        match name.parts.as_slice() {
            [single] => single.name == "Implementation" || self.named.contains(&single.name),
            [prefix, last] => {
                last.name == "Implementation" && self.namespaces.contains(&prefix.name)
            }
            parts => parts
                .last()
                .is_some_and(|last| last.name == "Implementation"),
        }
    }
}
