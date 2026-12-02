use crate::server::uri::path_to_file_uri;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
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
pub(crate) enum DeclarationKind {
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
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Declaration {
    kind: DeclarationKind,
    name: String,
    name_span: tsp::Span,
    full_span: tsp::Span,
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
    declarations: Vec<Declaration>,
    members: Vec<Member>,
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
        let mut declarations = Vec::new();
        let mut members = Vec::new();
        collect_declarations(&file.statements, &mut declarations, &mut members, None);
        Self {
            specifier,
            source,
            declarations,
            members,
        }
    }

    pub fn declaration_span(&self, name: &str) -> Option<tsp::Span> {
        self.declarations
            .iter()
            .find(|declaration| declaration.name == name)
            .map(|declaration| declaration.name_span)
    }

    pub(crate) fn declaration_kind(&self, name: &str) -> Option<DeclarationKind> {
        self.declarations
            .iter()
            .find(|declaration| declaration.name == name)
            .map(|declaration| declaration.kind)
    }

    pub fn enum_member_span(&self, enum_name: &str, member_name: &str) -> Option<tsp::Span> {
        self.members.iter().find_map(|member| {
            (member.kind == MemberKind::EnumMember
                && member.owner == enum_name
                && member.name == member_name)
                .then_some(member.name_span)
        })
    }

    pub fn member_span(&self, owner: &str, member_name: &str) -> Option<tsp::Span> {
        self.members.iter().find_map(|member| {
            (member.owner == owner && member.name == member_name).then_some(member.name_span)
        })
    }

    pub fn declaration_span_is_valid(&self, span: tsp::Span) -> bool {
        self.declarations
            .iter()
            .any(|declaration| declaration.name_span == span)
    }

    pub fn member_span_is_valid(&self, span: tsp::Span) -> bool {
        self.members.iter().any(|member| member.name_span == span)
    }
}

pub fn file(specifier: &str) -> Option<&'static StdFile> {
    STDLIB_FILES
        .iter()
        .find(|candidate| candidate.specifier == specifier)
}

pub fn file_path(specifier: &str) -> Option<StdFilePath> {
    let file = file(specifier)?;
    let path = standard_library_path(specifier)?;
    let source = fs::read_to_string(&path).unwrap_or_else(|_| file.source.to_owned());
    Some(StdFilePath {
        uri: path_to_file_uri(&path),
        source,
    })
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
    let specifier = if module == "std" { "std/index" } else { module };
    let path = standard_library_path(module)
        .unwrap_or_else(|| PathBuf::from(format!("{specifier}.d.tsp")));
    path_to_file_uri(&path)
}

fn standard_library_path(specifier: &str) -> Option<PathBuf> {
    file(specifier)?;
    let relative = stdlib_module_path(specifier)?;
    if let Some(root) = configured_stdlib_dir() {
        return Some(root.join(relative));
    }
    cached_stdlib_dir().ok().map(|root| root.join(relative))
}

fn stdlib_module_path(specifier: &str) -> Option<PathBuf> {
    match specifier {
        "std" => Some(PathBuf::from("index.d.tsp")),
        specifier => specifier
            .strip_prefix("std/")
            .map(|module| PathBuf::from(format!("{module}.d.tsp"))),
    }
}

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

fn collect_declarations(
    statements: &[tsp::ast::Statement],
    declarations: &mut Vec<Declaration>,
    members: &mut Vec<Member>,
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
        match &inner.kind {
            tsp::ast::StatementKind::Class(class) => {
                let name = class.name.name.clone();
                declarations.push(Declaration {
                    kind: DeclarationKind::Class,
                    name: name.clone(),
                    name_span: class.name.span,
                    full_span: class.span,
                });
                collect_class_members(&class.members, &name, members);
            }
            tsp::ast::StatementKind::Interface(interface) => {
                let name = interface.name.name.clone();
                declarations.push(Declaration {
                    kind: DeclarationKind::Interface,
                    name: name.clone(),
                    name_span: interface.name.span,
                    full_span: interface.span,
                });
                collect_interface_members(&interface.members, &name, members);
            }
            tsp::ast::StatementKind::Enum(enumeration) => {
                let name = enumeration.name.name.clone();
                declarations.push(Declaration {
                    kind: DeclarationKind::Enum,
                    name: name.clone(),
                    name_span: enumeration.name.span,
                    full_span: enumeration.span,
                });
                for member in enumeration.value_members() {
                    members.push(Member {
                        kind: MemberKind::EnumMember,
                        owner: name.clone(),
                        name: member.name.name.clone(),
                        name_span: member.name.span,
                    });
                }
            }
            tsp::ast::StatementKind::TypeAlias(alias) => declarations.push(Declaration {
                kind: DeclarationKind::TypeAlias,
                name: alias.name.name.clone(),
                name_span: alias.name.span,
                full_span: alias.span,
            }),
            tsp::ast::StatementKind::Annotation(annotation) => declarations.push(Declaration {
                kind: DeclarationKind::Annotation,
                name: annotation.name.name.clone(),
                name_span: annotation.name.span,
                full_span: annotation.span,
            }),
            tsp::ast::StatementKind::Macro(macro_declaration) => {
                declarations.push(Declaration {
                    kind: DeclarationKind::Macro,
                    name: macro_declaration.name.name.clone(),
                    name_span: macro_declaration.name.span,
                    full_span: macro_declaration.span,
                });
            }
            tsp::ast::StatementKind::Function(function) => {
                declarations.push(Declaration {
                    kind: DeclarationKind::Function,
                    name: function.name.name.clone(),
                    name_span: function.name.span,
                    full_span: function.span,
                });
            }
            tsp::ast::StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let tsp::ast::BindingPattern::Identifier(identifier) = &declaration.pattern {
                        declarations.push(Declaration {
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
                let prefix = namespace
                    .name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                collect_declarations(&namespace.body, declarations, members, Some(&prefix));
            }
            _ => {}
        }
        let _ = owner;
    }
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
