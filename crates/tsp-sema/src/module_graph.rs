//! Module graph construction and source loading.
//!
//! The graph always loads the embedded `std` module first, then the entry
//! module and every statically imported or re-exported module in deterministic
//! breadth-first order. Standard-library specifiers resolve through
//! [`crate::stdlib`]; relative specifiers are lexically normalized against the
//! importing module's directory and tried with the five supported extensions.
//! Syntax and loading diagnostics are collected alongside immutable ASTs.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::sync::Arc;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceId, SourceMap, Span};
use tsp_syntax::ast::SourceFile;
use tsp_syntax::{parse, parse_declaration};

use crate::model::walk::{walk_source_file, AstVisitor};
use crate::stdlib::is_std_specifier;
use crate::stdlib_cache::{cached_stdlib, CachedStdlib};
use crate::target::{
    filter_declaration_file_with_inactive, filter_source_file_with_inactive, CompilationTarget,
    InactiveRegion,
};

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
        let path = path.into();
        self.files.insert(canonicalize_path(&path), text.into());
    }

    pub fn with(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.add(path, text);
        self
    }
}

impl ModuleSource for MemoryFs {
    fn read_module(&self, path: &str) -> Option<String> {
        self.files.get(&canonicalize_path(path)).cloned()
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
        // Windows accepts forward-slash separators, so the canonical module
        // paths produced by this module are readable on every platform.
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
    /// Regions excluded from `ast` by conditional compilation for the active
    /// target, each paired with a target where the region is active.
    pub inactive_regions: Vec<InactiveRegion>,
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
    /// Lookup table for loader keys (`file:<path>` and `std:<specifier>`).
    pub by_key: HashMap<String, ModuleId>,
    /// Lookup table for canonical module paths.
    pub by_path: HashMap<String, ModuleId>,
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
            .unwrap_or_else(|| loader.load_missing_std("std"));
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
            by_key,
            ..
        } = loader;
        let mut by_path = HashMap::with_capacity(modules.len());
        for module in &modules {
            by_path.entry(module.path.clone()).or_insert(module.id);
        }
        Self {
            modules,
            entry: entry_id,
            std: std_id,
            sources,
            diagnostics,
            dependencies,
            target,
            by_key,
            by_path,
        }
    }

    pub fn module(&self, id: ModuleId) -> &LoadedModule {
        &self.modules[id.0 as usize]
    }

    pub fn module_by_path(&self, path: &str) -> Option<&LoadedModule> {
        let path = canonicalize_path(path);
        self.by_path.get(&path).map(|&id| self.module(id))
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
        if is_std_specifier(&specifier) {
            return self.by_key.get(&format!("std:{specifier}")).copied();
        }
        if !is_relative_specifier(&specifier) {
            return None;
        }
        let base = directory_of(&self.module(from).path);
        candidate_paths(&base, &specifier)
            .into_iter()
            .find_map(|path| {
                self.by_path
                    .get(&path)
                    .copied()
                    .filter(|&id| !self.module(id).is_stdlib)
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
            inactive_regions: module.inactive_regions.clone(),
        });
        self.dependencies.push(Vec::new());
        self.requests.push(module.requests.clone());
        self.by_key.insert(key, id);
        Some(id)
    }

    fn load_entry(&mut self, entry: &str) -> ModuleId {
        let path = canonicalize_path(entry);
        let text = self
            .fs
            .read_module(entry)
            .or_else(|| self.fs.read_module(&path));
        match text {
            Some(text) => self.intern(format!("file:{path}"), entry, &path, text),
            None => self.load_missing(
                &path,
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
        let path = canonicalize_path(path);
        let id = self.intern(format!("file:{path}"), &path, &path, String::new());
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
        let requests = collect_requests(&ast);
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
        for candidate in candidate_paths(&base, specifier) {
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
    specifier.starts_with("./")
        || specifier.starts_with("../")
        || specifier.starts_with(".\\")
        || specifier.starts_with("..\\")
}

/// Returns the decoded text of a module specifier without changing its source span.
pub fn specifier_text(raw: &str) -> Cow<'_, str> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .or_else(|| {
            raw.strip_prefix('\'')
                .and_then(|text| text.strip_suffix('\''))
        });
    match inner {
        Some(text) if text.contains('\\') => Cow::Owned(tsp_syntax::decode_string_literal(raw)),
        Some(text) => Cow::Borrowed(text),
        None => Cow::Borrowed(raw),
    }
}

/// Replaces Windows path separators with forward slashes.
fn normalize_separators(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

/// Parses the fixed root prefix of a separator-normalized path.
///
/// Rooted prefixes end with `/` (`/`, `C:/`, `//server/share/`), while the
/// drive-relative prefix `C:` does not. The returned remainder borrows from
/// `path` and still contains every unnormalized path segment.
fn split_root(path: &str) -> (String, &str) {
    if let Some(rest) = path.strip_prefix("//") {
        if rest.is_empty() || rest.starts_with('/') {
            return ("/".to_string(), path.trim_start_matches('/'));
        }
        let mut components = rest.splitn(3, '/');
        let server = components.next().unwrap_or_default();
        let share = components.next().unwrap_or_default();
        let remainder = components.next().unwrap_or_default();
        if share.is_empty() {
            return (format!("//{server}/"), "");
        }
        return (format!("//{server}/{share}/"), remainder);
    }
    if let Some(rest) = path.strip_prefix('/') {
        return ("/".to_string(), rest);
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.get(2) == Some(&b'/') {
            return (path[..3].to_string(), &path[3..]);
        }
        return (path[..2].to_string(), &path[2..]);
    }
    (String::new(), path)
}

/// Appends `path`'s segments to `segments`, folding `.` and `..`.
///
/// Rooted paths never climb above their root, so `..` cannot pop a Unix root,
/// a Windows drive root (`C:/`), or a UNC share (`//server/share/`). The
/// drive-relative prefix `C:` is kept intact as well.
fn apply_segments(segments: &mut Vec<String>, root: &str, path: &str) {
    let rooted = root.ends_with('/');
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if matches!(segments.last(), Some(last) if last.as_str() != "..") {
                    segments.pop();
                } else if !rooted {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_string()),
        }
    }
}

/// Renders a root prefix and normalized segments back into a path string.
fn render_path(root: &str, segments: &[String]) -> String {
    let mut path = String::from(root);
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            path.push('/');
        }
        path.push_str(segment);
    }
    path
}

/// Normalizes separators and `.`/`..` segments while preserving the root.
fn canonicalize_path(path: &str) -> String {
    let normalized = normalize_separators(path);
    let (root, remainder) = split_root(&normalized);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);
    render_path(&root, &segments)
}

fn directory_of(path: &str) -> String {
    let normalized = normalize_separators(path);
    let (root, remainder) = split_root(&normalized);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);
    segments.pop();
    render_path(&root, &segments)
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

/// Returns every filesystem candidate that a relative import from `from_path`
/// may resolve to, including candidates that do not currently exist.
///
/// Language servers use this to remember missing dependencies so creating one
/// later invalidates analyses that previously reported it as unresolved.
pub fn relative_import_candidates(from_path: &str, raw_specifier: &str) -> Vec<String> {
    let specifier = specifier_text(raw_specifier);
    if !is_relative_specifier(&specifier) {
        return Vec::new();
    }
    candidate_paths(&directory_of(&canonicalize_path(from_path)), &specifier)
}

fn normalize_path(base_dir: &str, specifier: &str) -> String {
    let normalized_base = normalize_separators(base_dir);
    let (root, remainder) = split_root(&normalized_base);
    let mut segments = Vec::new();
    apply_segments(&mut segments, &root, remainder);

    let normalized_specifier = normalize_separators(specifier);
    let (specifier_root, specifier_remainder) = split_root(&normalized_specifier);
    if specifier_root.is_empty() {
        apply_segments(&mut segments, &root, specifier_remainder);
        render_path(&root, &segments)
    } else {
        let mut specifier_segments = Vec::new();
        apply_segments(
            &mut specifier_segments,
            &specifier_root,
            specifier_remainder,
        );
        render_path(&specifier_root, &specifier_segments)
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
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_graph(entry: &str, files: &[(&str, &str)]) -> ModuleGraph {
        let mut fs = MemoryFs::new();
        for (path, source) in files {
            fs.add(*path, *source);
        }
        ModuleGraph::build(entry, &fs)
    }

    fn assert_no_diagnostics(graph: &ModuleGraph) {
        assert!(
            graph.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            graph
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>()
        );
    }

    fn module_paths(graph: &ModuleGraph) -> Vec<String> {
        let mut paths: Vec<String> = graph
            .iter()
            .filter(|module| !module.is_stdlib)
            .map(|module| module.path.clone())
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn directory_and_normalization_cover_unix_and_windows_roots() {
        assert_eq!(directory_of("/a/b/main.tsp"), "/a/b");
        assert_eq!(directory_of("/main.tsp"), "/");
        assert_eq!(directory_of("main.tsp"), "");
        assert_eq!(directory_of("dir/main.tsp"), "dir");
        assert_eq!(directory_of("dir\\main.tsp"), "dir");
        assert_eq!(directory_of("C:/Users/foo/main.tsp"), "C:/Users/foo");
        assert_eq!(directory_of("C:\\Users\\foo\\main.tsp"), "C:/Users/foo");
        assert_eq!(directory_of("C:\\main.tsp"), "C:/");
        assert_eq!(directory_of("C:relative\\main.tsp"), "C:relative");
        assert_eq!(
            directory_of("\\\\server\\share\\dir\\main.tsp"),
            "//server/share/dir"
        );
        assert_eq!(directory_of("//server/share/main.tsp"), "//server/share/");

        assert_eq!(normalize_path("/a/b", "../c"), "/a/c");
        assert_eq!(normalize_path("/", "../c"), "/c");
        assert_eq!(normalize_path("", "./c"), "c");
        assert_eq!(normalize_path("dir", "../c"), "c");
        assert_eq!(normalize_path("C:/Users/foo", "../bar"), "C:/Users/bar");
        assert_eq!(normalize_path("C:/", "../bar"), "C:/bar");
        assert_eq!(normalize_path("C:", "../bar"), "C:../bar");
        assert_eq!(
            normalize_path("//server/share/proj", "../bar"),
            "//server/share/bar"
        );
        assert_eq!(
            normalize_path("//server/share", "../../../bar"),
            "//server/share/bar"
        );
        assert_eq!(
            normalize_path("C:\\Users\\foo", ".\\bar\\..\\baz"),
            "C:/Users/foo/baz"
        );
        assert_eq!(
            canonicalize_path("C:\\Users\\foo\\..\\bar\\.\\main.tsp"),
            "C:/Users/bar/main.tsp"
        );
        assert_eq!(
            canonicalize_path("\\\\server\\share\\proj\\main.tsp"),
            "//server/share/proj/main.tsp"
        );
    }

    #[test]
    fn memory_fs_matches_forward_and_backslash_paths() {
        let fs = MemoryFs::new().with("C:\\dir\\main.tsp", "source");
        assert_eq!(fs.read_module("C:/dir/main.tsp").as_deref(), Some("source"));
        assert_eq!(
            fs.read_module("C:\\dir\\main.tsp").as_deref(),
            Some("source")
        );

        let fs = MemoryFs::new().with("C:/dir/main.tsp", "source");
        assert_eq!(
            fs.read_module("C:\\dir\\main.tsp").as_deref(),
            Some("source")
        );
        assert_eq!(fs.read_module("C:/dir/main.tsp").as_deref(), Some("source"));
    }

    #[test]
    fn escaped_relative_specifier_resolves_after_decoding() {
        let graph = build_graph(
            "/entry.tsp",
            &[
                (
                    "/entry.tsp",
                    r#"import { value } from "./dir/\u0061";
export const result: Int = value;
"#,
                ),
                ("/dir/a.tsp", "export const value: Int = 1;\n"),
            ],
        );
        assert_no_diagnostics(&graph);
        let dependency = graph
            .resolve_specifier(graph.entry, r#""./dir/\u0061""#)
            .expect("escaped module specifier resolves");
        assert_eq!(graph.module(dependency).path, "/dir/a.tsp");
        assert_eq!(graph.dependencies(graph.entry), &[dependency]);
    }

    #[test]
    fn windows_drive_paths_resolve_relative_parent_and_cyclic_imports() {
        let entry = r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\main.tsp";
        let graph = build_graph(
            entry,
            &[
                (
                    r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\main.tsp",
                    r#"import { doubleValue } from "./math_utils";
import { nested } from "./nested/a";
import { sibling } from "../sibling";

export let value: Int = doubleValue(1) + nested + sibling;
"#,
                ),
                (
                    r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\math_utils.tsp",
                    r#"import { value } from "./main";

export function doubleValue(v: Int): Int { return v * 2 + value; }
"#,
                ),
                (
                    r"C:\Users\RUNNER~1\AppData\Local\Temp\proj\nested\a.tsp",
                    "export let nested: Int = 1;\n",
                ),
                (
                    r"C:\Users\RUNNER~1\AppData\Local\Temp\sibling.tsp",
                    "export let sibling: Int = 1;\n",
                ),
            ],
        );
        assert_no_diagnostics(&graph);
        assert_eq!(
            module_paths(&graph),
            vec![
                "C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp",
                "C:/Users/RUNNER~1/AppData/Local/Temp/proj/math_utils.tsp",
                "C:/Users/RUNNER~1/AppData/Local/Temp/proj/nested/a.tsp",
                "C:/Users/RUNNER~1/AppData/Local/Temp/sibling.tsp",
            ]
        );

        let main_id = graph.entry;
        let entry_module = graph
            .module_by_path(entry)
            .expect("entry is found by its Windows path");
        assert_eq!(entry_module.id, main_id);
        assert_eq!(
            entry_module.path,
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp"
        );
        assert!(graph
            .module_by_path("C:/Users/RUNNER~1/AppData/Local/Temp/proj/main.tsp")
            .is_some());

        let math_id = graph
            .resolve_specifier(main_id, "./math_utils")
            .expect("math_utils resolves");
        assert_eq!(
            graph.module(math_id).path,
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/math_utils.tsp"
        );
        assert_eq!(
            graph.resolve_specifier(main_id, ".\\math_utils"),
            Some(math_id)
        );
        assert_eq!(
            graph
                .module(graph.resolve_specifier(main_id, "./nested/a").unwrap())
                .path,
            "C:/Users/RUNNER~1/AppData/Local/Temp/proj/nested/a.tsp"
        );
        assert_eq!(
            graph
                .module(graph.resolve_specifier(main_id, "../sibling").unwrap())
                .path,
            "C:/Users/RUNNER~1/AppData/Local/Temp/sibling.tsp"
        );
        // The cyclic back-import deduplicates to the entry module.
        assert_eq!(graph.resolve_specifier(math_id, "./main"), Some(main_id));
    }

    #[test]
    fn windows_drive_root_imports_preserve_drive_root() {
        let entry = r"C:\main.tsp";
        let graph = build_graph(
            entry,
            &[
                (
                    entry,
                    r#"import { dep } from "./dep";
import { rootParent } from "../dep";

export let value: Int = dep + rootParent;
"#,
                ),
                (
                    r"C:\dep.tsp",
                    "export let dep: Int = 1;\nexport let rootParent: Int = 2;\n",
                ),
            ],
        );
        assert_no_diagnostics(&graph);
        assert_eq!(module_paths(&graph), vec!["C:/dep.tsp", "C:/main.tsp"]);

        let main_id = graph.entry;
        let dep_id = graph
            .resolve_specifier(main_id, "./dep")
            .expect("`./dep` resolves from drive root");
        assert_eq!(graph.module(dep_id).path, "C:/dep.tsp");
        assert_eq!(
            graph.resolve_specifier(main_id, "../dep"),
            Some(dep_id),
            "`..` must not pop the drive root"
        );
        assert_eq!(
            graph.module_by_path("C:\\main.tsp").map(|m| m.id),
            Some(main_id)
        );
    }

    #[test]
    fn windows_drive_relative_paths_keep_drive_prefix() {
        let entry = r"C:relative\main.tsp";
        let graph = build_graph(
            entry,
            &[
                (entry, "import { dep } from \"./dep\";\n"),
                (r"C:relative\dep.tsp", "export let dep: Int = 1;\n"),
            ],
        );
        assert_no_diagnostics(&graph);
        assert_eq!(
            module_paths(&graph),
            vec!["C:relative/dep.tsp", "C:relative/main.tsp"]
        );
        assert_eq!(
            graph.module_by_path(r"C:relative\main.tsp").map(|m| m.id),
            Some(graph.entry)
        );
    }

    #[test]
    fn windows_unc_paths_preserve_server_and_share() {
        let entry = r"\\server\share\proj\main.tsp";
        let graph = build_graph(
            entry,
            &[
                (
                    entry,
                    r#"import { local } from "./dep";
import { parent } from "../dep";

export let value: Int = local + parent;
"#,
                ),
                (
                    r"\\server\share\proj\dep.tsp",
                    "export let local: Int = 1;\n",
                ),
                (r"\\server\share\dep.tsp", "export let parent: Int = 2;\n"),
            ],
        );
        assert_no_diagnostics(&graph);
        assert_eq!(
            module_paths(&graph),
            vec![
                "//server/share/dep.tsp",
                "//server/share/proj/dep.tsp",
                "//server/share/proj/main.tsp",
            ]
        );

        let main_id = graph.entry;
        assert_eq!(
            graph
                .module_by_path("//server/share/proj/main.tsp")
                .map(|m| m.id),
            Some(main_id)
        );
        assert_eq!(
            graph
                .module(graph.resolve_specifier(main_id, "./dep").unwrap())
                .path,
            "//server/share/proj/dep.tsp"
        );
        assert_eq!(
            graph
                .module(graph.resolve_specifier(main_id, "../dep").unwrap())
                .path,
            "//server/share/dep.tsp"
        );
    }

    #[test]
    fn unix_absolute_and_relative_paths_still_resolve() {
        let absolute = build_graph(
            "/virtual/project/main.tsp",
            &[
                (
                    "/virtual/project/main.tsp",
                    r#"import { dep } from "./dep";
import { parent } from "../dep";

export let value: Int = dep + parent;
"#,
                ),
                ("/virtual/project/dep.tsp", "export let dep: Int = 1;\n"),
                ("/virtual/dep.tsp", "export let parent: Int = 2;\n"),
            ],
        );
        assert_no_diagnostics(&absolute);
        assert_eq!(
            module_paths(&absolute),
            vec![
                "/virtual/dep.tsp",
                "/virtual/project/dep.tsp",
                "/virtual/project/main.tsp",
            ]
        );
        let main_id = absolute.entry;
        assert_eq!(
            absolute
                .module(absolute.resolve_specifier(main_id, "./dep").unwrap())
                .path,
            "/virtual/project/dep.tsp"
        );
        assert_eq!(
            absolute
                .module(absolute.resolve_specifier(main_id, "../dep").unwrap())
                .path,
            "/virtual/dep.tsp"
        );

        let root = build_graph(
            "/main.tsp",
            &[
                ("/main.tsp", "import { dep } from \"../dep\";\n"),
                ("/dep.tsp", "export let dep: Int = 1;\n"),
            ],
        );
        assert_no_diagnostics(&root);
        assert_eq!(module_paths(&root), vec!["/dep.tsp", "/main.tsp"]);
        assert_eq!(
            root.resolve_specifier(root.entry, "../dep"),
            root.module_by_path("/dep.tsp").map(|m| m.id)
        );

        let relative = build_graph(
            "dir/main.tsp",
            &[
                (
                    "dir/main.tsp",
                    r#"import { dep } from "./dep";
import { sibling } from "../sibling";

export let value: Int = dep + sibling;
"#,
                ),
                ("dir/dep.tsp", "export let dep: Int = 1;\n"),
                ("sibling.tsp", "export let sibling: Int = 2;\n"),
            ],
        );
        assert_no_diagnostics(&relative);
        assert_eq!(
            module_paths(&relative),
            vec!["dir/dep.tsp", "dir/main.tsp", "sibling.tsp"]
        );
        let main_id = relative.entry;
        assert_eq!(
            relative
                .module(relative.resolve_specifier(main_id, "./dep").unwrap())
                .path,
            "dir/dep.tsp"
        );
        assert_eq!(
            relative
                .module(relative.resolve_specifier(main_id, "../sibling").unwrap())
                .path,
            "sibling.tsp"
        );
    }
}
