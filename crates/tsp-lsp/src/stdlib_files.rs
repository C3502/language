use crate::server::uri::path_to_file_uri;
use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, File};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{LazyLock, OnceLock};
use tsp::stdlib_sources;

pub struct StdFilePath {
    pub uri: String,
    pub source: String,
}

pub(crate) fn is_prelude_class(module: &str, name: &str) -> bool {
    module == "std" && tsp::stdlib::PRELUDE_VALUES.contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DeclarationKind {
    Export,
    Enum,
    Interface,
    Class,
    TypeAlias,
    Annotation,
    Macro,
    Function,
    Const,
    Let,
    Namespace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdNamespaceMember {
    pub namespace: String,
    pub name: String,
    pub kind: DeclarationKind,
    pub span: tsp::Span,
    pub full_span: tsp::Span,
    pub return_type: Option<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Declaration {
    kind: DeclarationKind,
    name: String,
    name_span: tsp::Span,
    full_span: tsp::Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdTypeMemberKind {
    Method,
    Property,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdTypeMember {
    pub owner: String,
    pub name: String,
    pub kind: StdTypeMemberKind,
    pub span: tsp::Span,
    pub full_span: tsp::Span,
    pub is_static: bool,
    pub readonly: bool,
    pub is_default: bool,
    pub signature: String,
    pub return_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MemberKind {
    EnumMember,
    Method,
    Property,
}

#[derive(Debug, Clone)]
struct Member {
    kind: MemberKind,
    owner: String,
    name: String,
    name_span: tsp::Span,
}

#[derive(Debug, Clone)]
pub struct StdFile {
    pub specifier: &'static str,
    pub source: &'static str,
    declarations_by_name: HashMap<String, Vec<(DeclarationKind, tsp::Span, tsp::Span)>>,
    members_by_name: HashMap<(String, String), tsp::Span>,
    namespace_members_by_name: HashMap<(String, String), StdNamespaceMember>,
    namespace_members_by_namespace: HashMap<String, Vec<StdNamespaceMember>>,
    type_members_by_owner: HashMap<String, Vec<StdTypeMember>>,
    type_bases_by_owner: HashMap<String, Vec<String>>,
    declared_types: HashSet<String>,
    type_parameters_by_owner: HashMap<String, Vec<String>>,
    enum_members_by_name: HashMap<(String, String), tsp::Span>,
    enum_members_by_owner: HashMap<String, Vec<(String, tsp::Span)>>,
    declaration_spans: HashSet<(usize, usize)>,
    member_spans: HashSet<(usize, usize)>,
}

impl StdFile {
    fn new(specifier: &'static str, source: &'static str) -> Self {
        let path = stdlib_module_path(specifier).expect("embedded stdlib declaration path");
        let file = match tsp::parse_syntax_for_path(source, path) {
            Ok(file) => file,
            Err(diagnostics) => {
                panic!("embedded standard library `{specifier}` must parse: {diagnostics:?}")
            }
        };
        let mut output = CollectOutput::default();
        collect_declarations(&file.statements, source, &mut output, None);
        let CollectOutput {
            declarations,
            members,
            namespace_members,
            type_members,
            type_bases,
            declared_types,
            type_parameters_by_owner: type_parameters,
        } = output;
        let mut declarations_by_name: HashMap<
            String,
            Vec<(DeclarationKind, tsp::Span, tsp::Span)>,
        > = HashMap::new();
        let mut declaration_spans = HashSet::new();
        for declaration in &declarations {
            declarations_by_name
                .entry(declaration.name.clone())
                .or_default()
                .push((
                    declaration.kind,
                    declaration.name_span,
                    declaration.full_span,
                ));
            declaration_spans.insert((declaration.name_span.start, declaration.name_span.end));
        }
        let mut members_by_name = HashMap::new();
        let mut enum_members_by_name = HashMap::new();
        let mut enum_members_by_owner: HashMap<String, Vec<(String, tsp::Span)>> = HashMap::new();
        let mut member_spans = HashSet::new();
        for member in &members {
            let key = (member.owner.clone(), member.name.clone());
            if member.kind == MemberKind::EnumMember {
                enum_members_by_name
                    .entry(key.clone())
                    .or_insert(member.name_span);
                enum_members_by_owner
                    .entry(member.owner.clone())
                    .or_default()
                    .push((member.name.clone(), member.name_span));
            }
            members_by_name.entry(key).or_insert(member.name_span);
            member_spans.insert((member.name_span.start, member.name_span.end));
        }
        let mut type_members_by_owner: HashMap<String, Vec<StdTypeMember>> = HashMap::new();
        for member in &type_members {
            type_members_by_owner
                .entry(member.owner.clone())
                .or_default()
                .push(member.clone());
        }
        let mut type_bases_by_owner: HashMap<String, Vec<String>> = HashMap::new();
        for (owner, bases) in &type_bases {
            type_bases_by_owner
                .entry(owner.clone())
                .or_default()
                .extend(bases.iter().cloned());
        }
        let mut type_parameters_by_owner: HashMap<String, Vec<String>> = HashMap::new();
        for (owner, parameters) in type_parameters {
            type_parameters_by_owner.entry(owner).or_insert(parameters);
        }
        let mut namespace_members_by_name = HashMap::new();
        let mut namespace_members_by_namespace: HashMap<String, Vec<StdNamespaceMember>> =
            HashMap::new();
        for member in &namespace_members {
            let key = (member.namespace.clone(), member.name.clone());
            namespace_members_by_name
                .entry(key)
                .or_insert_with(|| member.clone());
            namespace_members_by_namespace
                .entry(member.namespace.clone())
                .or_default()
                .push(member.clone());
            member_spans.insert((member.span.start, member.span.end));
        }
        Self {
            specifier,
            source,
            declarations_by_name,
            members_by_name,
            namespace_members_by_name,
            enum_members_by_name,
            enum_members_by_owner,
            namespace_members_by_namespace,
            type_members_by_owner,
            type_bases_by_owner,
            declared_types,
            type_parameters_by_owner,
            declaration_spans,
            member_spans,
        }
    }

    pub fn declaration_span(&self, name: &str) -> Option<tsp::Span> {
        self.declarations_by_name
            .get(name)
            .and_then(|entries| entries.first())
            .map(|&(_, span, _)| span)
    }

    pub fn declaration_full_span(&self, name: &str) -> Option<tsp::Span> {
        self.declarations_by_name
            .get(name)
            .and_then(|entries| entries.first())
            .map(|&(_, _, full_span)| full_span)
    }

    pub(crate) fn declaration_kind(&self, name: &str) -> Option<DeclarationKind> {
        self.declarations_by_name
            .get(name)
            .and_then(|entries| entries.first())
            .map(|&(kind, _, _)| kind)
    }

    /// Every declaration registered under `name`; interfaces, namespaces and
    /// classes that share a single name stay distinguishable.
    pub fn declaration_kinds(&self, name: &str) -> Vec<DeclarationKind> {
        self.declarations_by_name
            .get(name)
            .map(|entries| entries.iter().map(|&(kind, _, _)| kind).collect())
            .unwrap_or_default()
    }

    pub fn declaration_span_of_kind(&self, name: &str, kind: DeclarationKind) -> Option<tsp::Span> {
        self.declarations_by_name
            .get(name)?
            .iter()
            .find(|&&(candidate, _, _)| candidate == kind)
            .map(|&(_, span, _)| span)
    }

    /// Name spans of every declaration registered under `name`.
    pub fn declaration_spans_of(&self, name: &str) -> Vec<tsp::Span> {
        self.declarations_by_name
            .get(name)
            .map(|entries| entries.iter().map(|&(_, span, _)| span).collect())
            .unwrap_or_default()
    }

    pub fn has_declaration_of_kind(&self, name: &str, kind: DeclarationKind) -> bool {
        self.declaration_span_of_kind(name, kind).is_some()
    }

    /// Members exported by `namespace`, in declaration order.
    pub fn namespace_members(&self, namespace: &str) -> &[StdNamespaceMember] {
        self.namespace_members_by_namespace
            .get(namespace)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn type_members(&self, owner: &str) -> &[StdTypeMember] {
        self.type_members_by_owner
            .get(owner)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn type_member(&self, owner: &str, name: &str, is_static: bool) -> Option<&StdTypeMember> {
        self.type_members(owner)
            .iter()
            .find(|member| member.name == name && member.is_static == is_static)
    }

    pub fn type_bases(&self, owner: &str) -> &[String] {
        self.type_bases_by_owner
            .get(owner)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn has_declared_type(&self, name: &str) -> bool {
        self.declared_types.contains(name)
    }

    pub fn type_parameters(&self, owner: &str) -> &[String] {
        self.type_parameters_by_owner
            .get(owner)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn namespace_member(&self, namespace: &str, name: &str) -> Option<&StdNamespaceMember> {
        self.namespace_members_by_name
            .get(&(namespace.to_owned(), name.to_owned()))
    }

    pub fn namespace_member_span(&self, namespace: &str, name: &str) -> Option<tsp::Span> {
        self.namespace_member(namespace, name)
            .map(|member| member.span)
    }

    pub fn line_at(&self, offset: usize) -> &str {
        let start = self.source[..offset.min(self.source.len())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let end = self.source[offset.min(self.source.len())..]
            .find('\n')
            .map_or(self.source.len(), |index| {
                offset.min(self.source.len()) + index
            });
        self.source[start..end].trim()
    }

    pub fn documentation_at(&self, offset: usize) -> Option<String> {
        declaration_markdown(self.source, offset)
    }

    pub fn enum_member_span(&self, enum_name: &str, member_name: &str) -> Option<tsp::Span> {
        self.enum_members_by_name
            .get(&(enum_name.to_owned(), member_name.to_owned()))
            .copied()
    }

    /// Enum members of `enum_name` in declaration order. Supports
    /// namespace-qualified enum names such as `Promise.SettledResult`.
    pub fn enum_members(&self, enum_name: &str) -> &[(String, tsp::Span)] {
        self.enum_members_by_owner
            .get(enum_name)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Source text of an enum member declaration without its trailing comma.
    pub fn enum_member_declaration(&self, enum_name: &str, member_name: &str) -> Option<String> {
        let span = self.enum_member_span(enum_name, member_name)?;
        let source = self.source.get(span.start..)?;
        let line_end = source.find('\n').unwrap_or(source.len());
        let line = source[..line_end].trim_start();
        let declaration = line.split("//").next().unwrap_or(line).trim();
        let declaration = declaration.trim_end_matches(',').trim_end();
        (!declaration.is_empty()).then(|| declaration.to_owned())
    }

    pub fn member_span(&self, owner: &str, member_name: &str) -> Option<tsp::Span> {
        self.members_by_name
            .get(&(owner.to_owned(), member_name.to_owned()))
            .copied()
    }

    pub fn declaration_span_is_valid(&self, span: tsp::Span) -> bool {
        self.declaration_spans.contains(&(span.start, span.end))
    }

    pub fn member_span_is_valid(&self, span: tsp::Span) -> bool {
        self.member_spans.contains(&(span.start, span.end))
    }
}

pub fn file(specifier: &str) -> Option<&'static StdFile> {
    STDLIB_FILES
        .iter()
        .find(|candidate| candidate.specifier == specifier)
}

pub fn file_by_uri(uri: &str) -> Option<&'static StdFile> {
    STDLIB_FILES.iter().find(|candidate| {
        #[cfg(target_arch = "wasm32")]
        {
            virtual_stdlib_path(candidate.specifier)
                .is_some_and(|path| path_to_file_uri(&path) == uri)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            standard_library_path(candidate.specifier)
                .is_some_and(|path| path_to_file_uri(&path) == uri)
        }
    })
}

pub fn file_path(specifier: &str) -> Option<StdFilePath> {
    let file = file(specifier)?;
    #[cfg(target_arch = "wasm32")]
    {
        let path = virtual_stdlib_path(specifier)?;
        return Some(StdFilePath {
            uri: path_to_file_uri(&path),
            source: file.source.to_owned(),
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = standard_library_path(specifier)?;
        let source = fs::read_to_string(&path).unwrap_or_else(|_| file.source.to_owned());
        Some(StdFilePath {
            uri: path_to_file_uri(&path),
            source,
        })
    }
}

pub fn file_uri(specifier: &str) -> Option<String> {
    file_path(specifier).map(|path| path.uri)
}

pub fn range_json(specifier: &str, span: tsp::Span) -> Option<serde_json::Value> {
    let path = file_path(specifier)?;
    let line_index = crate::text::LineIndex::new(&path.source);
    let (start_line, start_character) = line_index.position(&path.source, span.start);
    let (end_line, end_character) = line_index.position(&path.source, span.end);
    Some(serde_json::json!({
        "start": { "line": start_line, "character": start_character },
        "end": { "line": end_line, "character": end_character },
    }))
}

pub fn std_definition_uri(module: &str, _path: &[&str]) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        return file_uri(module).unwrap_or_else(|| {
            let specifier = if module == "std" { "std/index" } else { module };
            format!("tsp://stdlib/{specifier}.d.tsp")
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let specifier = if module == "std" { "std/index" } else { module };
        let path = standard_library_path(module)
            .unwrap_or_else(|| PathBuf::from(format!("{specifier}.d.tsp")));
        path_to_file_uri(&path)
    }
}

#[cfg(target_arch = "wasm32")]
fn virtual_stdlib_path(specifier: &str) -> Option<PathBuf> {
    let relative = stdlib_module_path(specifier)?;
    Some(PathBuf::from("/__tsp_virtual__/stdlib").join(relative))
}

#[cfg(not(target_arch = "wasm32"))]
fn standard_library_path(specifier: &str) -> Option<PathBuf> {
    file(specifier)?;
    let relative = stdlib_module_path(specifier)?;
    if let Some(root) = configured_stdlib_dir() {
        return Some(root.join(relative));
    }
    cached_stdlib_dir().ok().map(|root| root.join(relative))
}

#[cfg(not(target_arch = "wasm32"))]
fn stdlib_module_path(specifier: &str) -> Option<PathBuf> {
    match specifier {
        "std" => Some(PathBuf::from("index.d.tsp")),
        specifier => specifier
            .strip_prefix("std/")
            .map(|module| PathBuf::from(format!("{module}.d.tsp"))),
    }
}

#[cfg(target_arch = "wasm32")]
fn stdlib_module_path(specifier: &str) -> Option<PathBuf> {
    match specifier {
        "std" => Some(PathBuf::from("index.d.tsp")),
        specifier => specifier
            .strip_prefix("std/")
            .map(|module| PathBuf::from(format!("{module}.d.tsp"))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn configured_stdlib_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("TSP_STDLIB_DIR")?);
        let nested = path.join("std");
        let directory =
            if nested.join("index.d.tsp").is_file() || !path.join("index.d.tsp").is_file() {
                nested
            } else {
                path
            };
        Some(fs::canonicalize(&directory).unwrap_or(directory))
    })
    .clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn cached_stdlib_dir() -> std::io::Result<PathBuf> {
    static DIRS: LazyLock<Result<PathBuf, String>> = LazyLock::new(|| {
        let root = std::env::temp_dir()
            .join("tsp-lsp")
            .join("stdlib")
            .join(stdlib_sources::VERSION)
            .join(sources_fingerprint())
            .join("std");
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        for (specifier, source) in stdlib_sources::sources() {
            let relative = stdlib_module_path(specifier)
                .ok_or_else(|| format!("missing stdlib path for `{specifier}`"))?;
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let needs_write = fs::read(&path)
                .map(|existing| existing != source.as_bytes())
                .unwrap_or(true);
            if needs_write {
                let mut file = File::create(&path).map_err(|error| error.to_string())?;
                file.write_all(source.as_bytes())
                    .map_err(|error| error.to_string())?;
                let _ = file.flush();
            }
        }
        Ok(root)
    });
    DIRS.as_ref()
        .map(Clone::clone)
        .map_err(|error| std::io::Error::other(error.clone()))
}

#[cfg(not(target_arch = "wasm32"))]
fn sources_fingerprint() -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut sources: Vec<_> = stdlib_sources::sources().collect();
    sources.sort_unstable();
    let mut hasher = DefaultHasher::new();
    sources.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub fn files() -> impl Iterator<Item = &'static StdFile> {
    STDLIB_FILES.iter()
}

static STDLIB_FILES: std::sync::LazyLock<Vec<StdFile>> = std::sync::LazyLock::new(|| {
    stdlib_sources::sources()
        .map(|(specifier, source)| StdFile::new(specifier, source))
        .collect()
});

#[derive(Default)]
struct CollectOutput {
    declarations: Vec<Declaration>,
    members: Vec<Member>,
    namespace_members: Vec<StdNamespaceMember>,
    type_members: Vec<StdTypeMember>,
    type_bases: Vec<(String, Vec<String>)>,
    declared_types: HashSet<String>,
    type_parameters_by_owner: Vec<(String, Vec<String>)>,
}

fn collect_declarations(
    statements: &[tsp::ast::Statement],
    source: &str,
    output: &mut CollectOutput,
    owner: Option<&str>,
) {
    for statement in statements {
        let inner = match &statement.kind {
            tsp::ast::StatementKind::Export(export) => match &export.kind {
                tsp::ast::ExportKind::Declaration(inner)
                | tsp::ast::ExportKind::DefaultDeclaration(inner) => inner.as_ref(),
                _ => continue,
            },
            _ => statement,
        };
        let mut push_declaration = |declaration: Declaration| {
            if let Some(namespace) = owner {
                let return_type = (declaration.kind == DeclarationKind::Function)
                    .then(|| function_return_type(source, declaration.full_span))
                    .flatten();
                output.namespace_members.push(StdNamespaceMember {
                    namespace: namespace.to_owned(),
                    name: declaration.name.clone(),
                    kind: declaration.kind,
                    span: declaration.name_span,
                    full_span: declaration.full_span,
                    return_type,
                });
            } else if !matches!(declaration.kind, DeclarationKind::Namespace) {
                output.declarations.push(declaration);
            }
        };
        match &inner.kind {
            tsp::ast::StatementKind::Class(class) => {
                let name = class.name.name.clone();
                push_declaration(Declaration {
                    kind: DeclarationKind::Class,
                    name: name.clone(),
                    name_span: class.name.span,
                    full_span: class.span,
                });
                let mut members = Vec::new();
                collect_class_members(&class.members, &name, &mut members);
                let mut type_members = Vec::new();
                collect_class_type_members(source, &class.members, &name, &mut type_members);
                let bases = match class.extends.as_ref() {
                    Some(tsp::ast::ClassHeritage::Type(node)) => {
                        type_node_name(node).into_iter().collect()
                    }
                    _ => Vec::new(),
                };
                let parameters = class
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.clone())
                    .collect::<Vec<_>>();
                output.declared_types.insert(name.clone());
                output.type_bases.push((name.clone(), bases.clone()));
                output
                    .type_parameters_by_owner
                    .push((name.clone(), parameters.clone()));
                if let Some(prefix) = owner {
                    let qualified = format!("{prefix}.{name}");
                    output.declared_types.insert(qualified.clone());
                    output.type_bases.push((qualified.clone(), bases));
                    output
                        .type_parameters_by_owner
                        .push((qualified.clone(), parameters));
                    for member in &members {
                        output.members.push(Member {
                            owner: qualified.clone(),
                            ..member.clone()
                        });
                    }
                    for member in &type_members {
                        output.type_members.push(StdTypeMember {
                            owner: qualified.clone(),
                            ..member.clone()
                        });
                    }
                }
                output.members.extend(members);
                output.type_members.extend(type_members);
            }
            tsp::ast::StatementKind::Interface(interface) => {
                let name = interface.name.name.clone();
                push_declaration(Declaration {
                    kind: DeclarationKind::Interface,
                    name: name.clone(),
                    name_span: interface.name.span,
                    full_span: interface.span,
                });
                let mut members = Vec::new();
                collect_interface_members(&interface.members, &name, &mut members);
                let mut type_members = Vec::new();
                collect_interface_type_members(
                    source,
                    &interface.members,
                    &name,
                    &mut type_members,
                );
                let bases: Vec<String> = interface
                    .extends
                    .iter()
                    .filter_map(type_node_name)
                    .collect();
                let parameters = interface
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.clone())
                    .collect::<Vec<_>>();
                output.declared_types.insert(name.clone());
                output.type_bases.push((name.clone(), bases.clone()));
                output
                    .type_parameters_by_owner
                    .push((name.clone(), parameters.clone()));
                if let Some(prefix) = owner {
                    let qualified = format!("{prefix}.{name}");
                    output.declared_types.insert(qualified.clone());
                    output.type_bases.push((qualified.clone(), bases));
                    output
                        .type_parameters_by_owner
                        .push((qualified.clone(), parameters));
                    for member in &members {
                        output.members.push(Member {
                            owner: qualified.clone(),
                            ..member.clone()
                        });
                    }
                    for member in &type_members {
                        output.type_members.push(StdTypeMember {
                            owner: qualified.clone(),
                            ..member.clone()
                        });
                    }
                }
                output.members.extend(members);
                output.type_members.extend(type_members);
            }
            tsp::ast::StatementKind::Enum(enumeration) => {
                let name = enumeration.name.name.clone();
                push_declaration(Declaration {
                    kind: DeclarationKind::Enum,
                    name: name.clone(),
                    name_span: enumeration.name.span,
                    full_span: enumeration.span,
                });
                output.declared_types.insert(name.clone());
                let qualified_owner = owner.map(|prefix| format!("{prefix}.{name}"));
                if let Some(prefix) = owner {
                    output.declared_types.insert(format!("{prefix}.{name}"));
                }
                for member in enumeration.value_members() {
                    output.members.push(Member {
                        kind: MemberKind::EnumMember,
                        owner: name.clone(),
                        name: member.name.name.clone(),
                        name_span: member.name.span,
                    });
                    if let Some(qualified) = &qualified_owner {
                        output.members.push(Member {
                            kind: MemberKind::EnumMember,
                            owner: qualified.clone(),
                            name: member.name.name.clone(),
                            name_span: member.name.span,
                        });
                    }
                }
            }
            tsp::ast::StatementKind::TypeAlias(alias) => {
                let name = alias.name.name.clone();
                push_declaration(Declaration {
                    kind: DeclarationKind::TypeAlias,
                    name: name.clone(),
                    name_span: alias.name.span,
                    full_span: alias.span,
                });
                output.declared_types.insert(name.clone());
                if let Some(prefix) = owner {
                    output.declared_types.insert(format!("{prefix}.{name}"));
                }
            }
            tsp::ast::StatementKind::Annotation(annotation) => push_declaration(Declaration {
                kind: DeclarationKind::Annotation,
                name: annotation.name.name.clone(),
                name_span: annotation.name.span,
                full_span: annotation.span,
            }),
            tsp::ast::StatementKind::Macro(macro_declaration) => {
                push_declaration(Declaration {
                    kind: DeclarationKind::Macro,
                    name: macro_declaration.name.name.clone(),
                    name_span: macro_declaration.name.span,
                    full_span: macro_declaration.span,
                });
            }
            tsp::ast::StatementKind::Function(function) => {
                push_declaration(Declaration {
                    kind: DeclarationKind::Function,
                    name: function.name.name.clone(),
                    name_span: function.name.span,
                    full_span: function.span,
                });
            }
            tsp::ast::StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let tsp::ast::BindingPattern::Identifier(identifier) = &declaration.pattern {
                        push_declaration(Declaration {
                            kind: match variable.kind {
                                tsp::ast::VariableKind::Const => DeclarationKind::Const,
                                tsp::ast::VariableKind::Let => DeclarationKind::Let,
                            },
                            name: identifier.name.clone(),
                            name_span: identifier.span,
                            full_span: statement.span,
                        });
                    }
                }
            }
            tsp::ast::StatementKind::Namespace(namespace) => {
                let namespace_name = namespace
                    .name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                let prefix = match owner {
                    Some(parent) => format!("{parent}.{namespace_name}"),
                    None => namespace_name,
                };
                if let Some(parent) = owner {
                    for segment in &namespace.name.segments {
                        output.namespace_members.push(StdNamespaceMember {
                            namespace: parent.to_owned(),
                            name: segment.name.clone(),
                            kind: DeclarationKind::Namespace,
                            span: segment.span,
                            full_span: namespace.span,
                            return_type: None,
                        });
                    }
                } else {
                    let segment = namespace
                        .name
                        .segments
                        .last()
                        .expect("namespace name has a segment");
                    output.declarations.push(Declaration {
                        kind: DeclarationKind::Namespace,
                        name: segment.name.clone(),
                        name_span: segment.span,
                        full_span: namespace.span,
                    });
                }
                collect_declarations(&namespace.body, source, output, Some(&prefix));
            }
            _ => {}
        }
    }
}

pub fn declaration_markdown(source: &str, start: usize) -> Option<String> {
    let start = start.min(source.len());
    let prefix = &source[..start];
    let close = prefix.rfind("*/")?;
    let gap = &prefix[close + 2..];
    if !gap.split_whitespace().all(is_declaration_gap_token) {
        return None;
    }
    let open = prefix[..close].rfind("/*")?;
    if !prefix[open..].starts_with("/**") {
        return None;
    }
    let documentation = prefix[open + 3..close]
        .lines()
        .map(|line| {
            let trimmed = line.trim_start_matches([' ', '\t']);
            let trimmed = trimmed.strip_prefix('*').unwrap_or(trimmed);
            trimmed.strip_prefix(' ').unwrap_or(trimmed)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = documentation.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn is_declaration_gap_token(token: &str) -> bool {
    matches!(
        token,
        "export"
            | "default"
            | "declare"
            | "abstract"
            | "static"
            | "public"
            | "private"
            | "protected"
            | "readonly"
            | "override"
            | "async"
            | "class"
            | "interface"
            | "enum"
            | "type"
            | "function"
            | "let"
            | "const"
            | "macro"
            | "annotation"
            | "namespace"
            | "get"
            | "set"
    ) || (token.starts_with('@') && token.len() > 1)
}

fn collect_class_members(members: &[tsp::ast::ClassMember], owner: &str, output: &mut Vec<Member>) {
    for member in members {
        match &member.kind {
            tsp::ast::ClassMemberKind::Field(field) => {
                push_member_name(output, MemberKind::Property, owner, &field.name);
            }
            tsp::ast::ClassMemberKind::Method(method) => {
                push_member_name(output, MemberKind::Method, owner, &method.name);
            }
            tsp::ast::ClassMemberKind::Getter(accessor)
            | tsp::ast::ClassMemberKind::Setter(accessor) => {
                push_member_name(output, MemberKind::Method, owner, &accessor.name);
            }
            _ => {}
        }
    }
}

fn collect_interface_members(
    members: &[tsp::ast::InterfaceMember],
    owner: &str,
    output: &mut Vec<Member>,
) {
    for member in members {
        match &member.kind {
            tsp::ast::InterfaceMemberKind::Field(field) => {
                push_member_name(output, MemberKind::Property, owner, &field.name);
            }
            tsp::ast::InterfaceMemberKind::Method(method) => {
                push_member_name(output, MemberKind::Method, owner, &method.name);
            }
            tsp::ast::InterfaceMemberKind::Getter(accessor)
            | tsp::ast::InterfaceMemberKind::Setter(accessor) => {
                push_member_name(output, MemberKind::Method, owner, &accessor.name);
            }
            _ => {}
        }
    }
}

fn type_node_name(node: &tsp::ast::TypeNode) -> Option<String> {
    match &node.kind {
        tsp::ast::TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        tsp::ast::TypeNodeKind::Qualified { name, .. } => Some(
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        ),
        _ => None,
    }
}

fn collect_interface_type_members(
    source: &str,
    members: &[tsp::ast::InterfaceMember],
    owner: &str,
    output: &mut Vec<StdTypeMember>,
) {
    for member in members {
        let (kind, name) = match &member.kind {
            tsp::ast::InterfaceMemberKind::Field(field) => {
                (StdTypeMemberKind::Property, &field.name)
            }
            tsp::ast::InterfaceMemberKind::Method(method) => {
                (StdTypeMemberKind::Method, &method.name)
            }
            tsp::ast::InterfaceMemberKind::Getter(accessor)
            | tsp::ast::InterfaceMemberKind::Setter(accessor) => {
                (StdTypeMemberKind::Method, &accessor.name)
            }
            _ => continue,
        };
        let Some(identifier) = name.as_identifier() else {
            continue;
        };
        output.push(StdTypeMember {
            owner: owner.to_owned(),
            name: identifier.name.clone(),
            kind,
            span: identifier.span,
            full_span: member.span,
            is_static: false,
            readonly: matches!(
                &member.kind,
                tsp::ast::InterfaceMemberKind::Field(field) if field.modifiers.is_readonly
            ),
            is_default: match &member.kind {
                tsp::ast::InterfaceMemberKind::Method(method)
                | tsp::ast::InterfaceMemberKind::Getter(method)
                | tsp::ast::InterfaceMemberKind::Setter(method) => method.is_default,
                _ => false,
            },
            signature: member_signature(source, member.span),
            return_type: member_return_type(source, member.span, kind),
        });
    }
}

fn collect_class_type_members(
    source: &str,
    members: &[tsp::ast::ClassMember],
    owner: &str,
    output: &mut Vec<StdTypeMember>,
) {
    for member in members {
        let (kind, name) = match &member.kind {
            tsp::ast::ClassMemberKind::Field(field) => (StdTypeMemberKind::Property, &field.name),
            tsp::ast::ClassMemberKind::Method(method) => (StdTypeMemberKind::Method, &method.name),
            tsp::ast::ClassMemberKind::Getter(accessor)
            | tsp::ast::ClassMemberKind::Setter(accessor) => {
                (StdTypeMemberKind::Method, &accessor.name)
            }
            _ => continue,
        };
        let Some(identifier) = name.as_identifier() else {
            continue;
        };
        output.push(StdTypeMember {
            owner: owner.to_owned(),
            name: identifier.name.clone(),
            kind,
            span: identifier.span,
            full_span: member.span,
            is_static: match &member.kind {
                tsp::ast::ClassMemberKind::Field(field) => field.modifiers.is_static,
                tsp::ast::ClassMemberKind::Method(method) => method.modifiers.is_static,
                tsp::ast::ClassMemberKind::Getter(accessor)
                | tsp::ast::ClassMemberKind::Setter(accessor) => accessor.modifiers.is_static,
                _ => false,
            },
            is_default: false,
            readonly: match &member.kind {
                tsp::ast::ClassMemberKind::Field(field) => field.modifiers.is_readonly,
                _ => false,
            },
            signature: member_signature(source, member.span),
            return_type: member_return_type(source, member.span, kind),
        });
    }
}

fn member_signature(source: &str, span: tsp::Span) -> String {
    let signature = source
        .get(span.start.min(source.len())..span.end.min(source.len()))
        .unwrap_or_default()
        .trim()
        .trim_end_matches(';')
        .trim();
    strip_default_modifier(signature).to_owned()
}

fn strip_default_modifier(signature: &str) -> &str {
    let mut signature = signature.trim();
    while let Some(rest) = signature.strip_prefix("default ") {
        signature = rest.trim_start();
    }
    signature
}

fn member_return_type(source: &str, span: tsp::Span, kind: StdTypeMemberKind) -> Option<String> {
    let signature = member_signature(source, span);
    match kind {
        StdTypeMemberKind::Method => signature
            .rsplit_once("):")
            .map(|(_, return_type)| return_type.trim().to_owned()),
        StdTypeMemberKind::Property => signature
            .split_once(':')
            .map(|(_, return_type)| return_type.trim().to_owned()),
    }
}

fn function_return_type(source: &str, span: tsp::Span) -> Option<String> {
    source
        .get(span.start.min(source.len())..span.end.min(source.len()))
        .and_then(|signature| signature.rsplit_once("):"))
        .map(|(_, return_type)| {
            return_type
                .split('{')
                .next()
                .unwrap_or(return_type)
                .trim()
                .to_owned()
        })
}

fn push_member_name(
    output: &mut Vec<Member>,
    kind: MemberKind,
    owner: &str,
    name: &tsp::ast::MemberName,
) {
    let Some(identifier) = name.as_identifier() else {
        return;
    };
    output.push(Member {
        kind,
        owner: owner.to_owned(),
        name: identifier.name.clone(),
        name_span: identifier.span,
    });
}
