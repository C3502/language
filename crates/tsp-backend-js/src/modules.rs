//! Compile-time structural analysis used by the JavaScript emitter:
//! interface default methods, enum categories and top-level value bindings.

use std::collections::{BTreeSet, HashMap};

use tsp::ast::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefaultMemberKind {
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone)]
pub(crate) struct DefaultMember {
    pub name: String,
    pub kind: DefaultMemberKind,
    pub declaration: InterfaceMethodDeclaration,
}

#[derive(Debug, Default, Clone)]
struct InterfaceEntry {
    extends: Vec<String>,
    members: Vec<DefaultMember>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct InterfaceDefaults {
    interfaces: HashMap<String, InterfaceEntry>,
}

fn entity_simple_name(name: &EntityName) -> String {
    name.segments
        .last()
        .map(|segment| segment.name.clone())
        .unwrap_or_default()
}

fn type_node_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => Some(entity_simple_name(name)),
        TypeNodeKind::Parenthesized(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner) => type_node_name(inner),
        _ => None,
    }
}

/// Whether a type node names the `Iterator.Object` interface, which receives
/// runtime-installed iterator helper defaults instead of compile-time bodies.
pub(crate) fn is_iterator_object_type(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Qualified { name, .. } => {
            let count = name.segments.len();
            count >= 2
                && name.segments[count - 2].name == "Iterator"
                && name.segments[count - 1].name == "Object"
        }
        TypeNodeKind::Parenthesized(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner) => is_iterator_object_type(inner),
        _ => false,
    }
}

fn member_name_text(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

impl InterfaceDefaults {
    pub(crate) fn collect(source_file: &SourceFile) -> Self {
        let mut defaults = Self::default();
        defaults.collect_statements(&source_file.statements);
        defaults
    }

    fn collect_statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Interface(declaration) => self.collect_interface(declaration),
                StatementKind::Export(declaration) => match &declaration.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                        self.collect_statements(std::slice::from_ref(inner.as_ref()));
                    }
                    _ => {}
                },
                StatementKind::Namespace(namespace) => self.collect_statements(&namespace.body),
                _ => {}
            }
        }
    }

    fn collect_interface(&mut self, declaration: &InterfaceDeclaration) {
        let mut entry = InterfaceEntry::default();
        for parent in &declaration.extends {
            if let Some(name) = type_node_name(parent) {
                entry.extends.push(name);
            }
        }
        for member in &declaration.members {
            let (kind, method) = match &member.kind {
                InterfaceMemberKind::Method(method) if method.body.is_some() => {
                    (DefaultMemberKind::Method, method)
                }
                InterfaceMemberKind::Getter(method) if method.body.is_some() => {
                    (DefaultMemberKind::Getter, method)
                }
                InterfaceMemberKind::Setter(method) if method.body.is_some() => {
                    (DefaultMemberKind::Setter, method)
                }
                _ => continue,
            };
            let Some(name) = member_name_text(&method.name) else {
                continue;
            };
            entry.members.push(DefaultMember {
                name,
                kind,
                declaration: method.clone(),
            });
        }
        self.interfaces.insert(declaration.name.name.clone(), entry);
    }

    fn gather(
        &self,
        interface: &str,
        visiting: &mut BTreeSet<String>,
        out: &mut Vec<DefaultMember>,
    ) {
        if !visiting.insert(interface.to_owned()) {
            return;
        }
        let Some(entry) = self.interfaces.get(interface) else {
            return;
        };
        for parent in &entry.extends {
            self.gather(parent, visiting, out);
        }
        out.extend(entry.members.iter().cloned());
    }

    pub(crate) fn defaults_for(
        &self,
        implements: &[TypeNode],
        overridden: &BTreeSet<String>,
    ) -> Vec<DefaultMember> {
        let mut visited = BTreeSet::new();
        let mut gathered = Vec::new();
        for implemented in implements {
            if let Some(name) = type_node_name(implemented) {
                self.gather(&name, &mut visited, &mut gathered);
            }
        }
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for member in gathered {
            if overridden.contains(&member.name) || !seen.insert(member.name.clone()) {
                continue;
            }
            result.push(member);
        }
        result
    }

    pub(crate) fn merge(&mut self, other: InterfaceDefaults) {
        for (name, entry) in other.interfaces {
            self.interfaces.entry(name).or_insert(entry);
        }
    }

    /// Every nominal interface name known at runtime: declared interfaces plus
    /// the standard library protocol interfaces.
    pub(crate) fn is_interface(&self, name: &str) -> bool {
        STD_INTERFACES.contains(&name) || self.interfaces.contains_key(name)
    }

    /// Expands implemented interface names with transitive `extends` clauses.
    pub(crate) fn expand_interface_names(&self, implemented: &[TypeNode]) -> Vec<String> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = Vec::new();
        for type_node in implemented {
            if is_iterator_object_type(type_node) {
                for name in ["IteratorObject", "Iterator", "Iterable", "Disposable"] {
                    stack.push(name.to_owned());
                }
                continue;
            }
            if let Some(name) = type_node_name(type_node) {
                stack.push(name);
            }
        }
        while let Some(name) = stack.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(entry) = self.interfaces.get(&name) {
                for parent in &entry.extends {
                    stack.push(parent.clone());
                }
            }
            result.push(name);
        }
        result
    }
}

/// The exported names of a module, split by whether they have a runtime
/// representation.
///
/// Macros, type aliases, interfaces and annotations only exist while the
/// compiler runs, so importing them must not create a runtime binding.
#[derive(Debug, Default, Clone)]
pub(crate) struct ModuleExports {
    /// Names that only exist at compile time.
    pub(crate) compile_time: BTreeSet<String>,
    /// Names that have a runtime binding.
    pub(crate) runtime: BTreeSet<String>,
    /// Whether the module body only contains compile-time declarations, so the
    /// module never needs to be initialized at runtime.
    pub(crate) body_is_compile_time_only: bool,
}

impl ModuleExports {
    /// Whether the named export only exists at compile time.
    pub(crate) fn is_compile_time(&self, name: &str) -> bool {
        self.compile_time.contains(name)
    }

    fn insert(&mut self, name: String, compile_time: bool) {
        if compile_time {
            self.compile_time.insert(name);
        } else {
            self.runtime.insert(name);
        }
    }

    fn merge(&mut self, other: &ModuleExports) {
        self.compile_time.extend(other.compile_time.iter().cloned());
        self.runtime.extend(other.runtime.iter().cloned());
    }
}

/// Collects the exported names of a module.
///
/// `resolve` maps a relative module specifier to the exports of the module it
/// refers to, so that `export { X } from "./other"` is classified as well.
pub(crate) fn collect_module_exports(
    source_file: &SourceFile,
    resolve: &dyn Fn(&str) -> Option<ModuleExports>,
) -> ModuleExports {
    let mut locals: HashMap<String, bool> = HashMap::new();
    collect_local_bindings(&source_file.statements, "", &mut locals);
    let mut exports = ModuleExports {
        body_is_compile_time_only: is_compile_time_only_body(&source_file.statements, &locals),
        ..ModuleExports::default()
    };
    collect_exported_names(&source_file.statements, &locals, resolve, &mut exports);
    exports
}

/// Names of top-level bindings that only exist at compile time.
pub(crate) fn collect_compile_time_names(source_file: &SourceFile) -> BTreeSet<String> {
    let mut locals: HashMap<String, bool> = HashMap::new();
    collect_local_bindings(&source_file.statements, "", &mut locals);
    locals
        .into_iter()
        .filter(|(_, compile_time)| *compile_time)
        .map(|(name, _)| name)
        .collect()
}

/// Records every top-level binding of a module and whether it only exists at
/// compile time.
fn collect_local_bindings(
    statements: &[Statement],
    prefix: &str,
    locals: &mut HashMap<String, bool>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Function(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), false);
            }
            StatementKind::Class(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), false);
            }
            StatementKind::Enum(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), false);
            }
            StatementKind::Variable(declaration) => {
                for declarator in &declaration.declarations {
                    let mut names = BTreeSet::new();
                    collect_pattern_names(&declarator.pattern, &mut names);
                    for name in names {
                        locals.insert(qualified_name(prefix, &name), false);
                    }
                }
            }
            StatementKind::Macro(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), true);
            }
            StatementKind::Interface(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), true);
            }
            StatementKind::TypeAlias(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), true);
            }
            StatementKind::Annotation(declaration) => {
                locals.insert(qualified_name(prefix, &declaration.name.name), true);
            }
            StatementKind::Namespace(namespace) => {
                let name = namespace
                    .name
                    .segments
                    .first()
                    .map(|segment| segment.name.clone())
                    .unwrap_or_default();
                let nested = qualified_name(prefix, &name);
                locals.insert(nested.clone(), false);
                collect_local_bindings(&namespace.body, &nested, locals);
            }
            StatementKind::Export(declaration) => match &declaration.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_local_bindings(std::slice::from_ref(inner.as_ref()), prefix, locals);
                }
                _ => {}
            },
            StatementKind::DeclareGlobal(global) => {
                collect_local_bindings(&global.body, prefix, locals);
            }
            _ => {}
        }
    }
}

/// Whether a module body holds nothing but compile-time declarations, so the
/// module never has to be initialized at runtime.
fn is_compile_time_only_body(statements: &[Statement], locals: &HashMap<String, bool>) -> bool {
    statements.iter().all(|statement| match &statement.kind {
        StatementKind::Import(_) => true,
        StatementKind::Export(declaration) => match &declaration.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                crate::is_compile_time_statement(inner)
            }
            ExportKind::DefaultExpression(_) => false,
            ExportKind::Named {
                specifiers,
                source: None,
                ..
            } => specifiers.iter().all(|specifier| {
                specifier.is_type_only
                    || specifier
                        .local
                        .as_identifier()
                        .is_some_and(|local| locals.get(&local.name).copied().unwrap_or(false))
            }),
            ExportKind::Named {
                source: Some(_), ..
            } => false,
            ExportKind::All {
                is_type_only: true, ..
            } => true,
            ExportKind::All { .. } => false,
        },
        _ => crate::is_compile_time_statement(statement),
    })
}

/// Collects the names every export declaration makes visible.
fn collect_exported_names(
    statements: &[Statement],
    locals: &HashMap<String, bool>,
    resolve: &dyn Fn(&str) -> Option<ModuleExports>,
    exports: &mut ModuleExports,
) {
    for statement in statements {
        let StatementKind::Export(declaration) = &statement.kind else {
            continue;
        };
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                for name in declaration_binding_names(inner) {
                    exports.insert(name, crate::is_compile_time_statement(inner));
                }
            }
            ExportKind::DefaultDeclaration(inner) => {
                exports.insert(
                    "default".to_owned(),
                    crate::is_compile_time_statement(inner),
                );
            }
            ExportKind::DefaultExpression(_) => {
                exports.insert("default".to_owned(), false);
            }
            ExportKind::Named {
                specifiers, source, ..
            } => {
                for specifier in specifiers {
                    let Some(local) = specifier.local.as_identifier() else {
                        continue;
                    };
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map_or_else(|| local.name.clone(), export_name);
                    let compile_time = match source {
                        None => locals.get(&local.name).copied().unwrap_or(false),
                        Some(source) => resolve(&source.value)
                            .is_some_and(|target| target.is_compile_time(&local.name)),
                    };
                    exports.insert(exported, compile_time);
                }
            }
            ExportKind::All {
                namespace, source, ..
            } => {
                let Some(target) = resolve(&source.value) else {
                    continue;
                };
                match namespace {
                    Some(name) => {
                        exports.insert(export_name(name), false);
                    }
                    None => exports.merge(&target),
                }
            }
        }
    }
}

/// The names a declaration binds.
fn declaration_binding_names(statement: &Statement) -> Vec<String> {
    match &statement.kind {
        StatementKind::Function(declaration) => vec![declaration.name.name.clone()],
        StatementKind::Class(declaration) => vec![declaration.name.name.clone()],
        StatementKind::Enum(declaration) => vec![declaration.name.name.clone()],
        StatementKind::Variable(declaration) => {
            let mut names = BTreeSet::new();
            for declarator in &declaration.declarations {
                collect_pattern_names(&declarator.pattern, &mut names);
            }
            names.into_iter().collect()
        }
        StatementKind::Namespace(namespace) => namespace
            .name
            .segments
            .first()
            .map(|segment| vec![segment.name.clone()])
            .unwrap_or_default(),
        StatementKind::Macro(declaration) => vec![declaration.name.name.clone()],
        StatementKind::Interface(declaration) => vec![declaration.name.name.clone()],
        StatementKind::TypeAlias(declaration) => vec![declaration.name.name.clone()],
        StatementKind::Annotation(declaration) => vec![declaration.name.name.clone()],
        _ => Vec::new(),
    }
}

/// The exported name of a module export name.
fn export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

/// Joins a namespace prefix and a local name.
fn qualified_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

/// Standard library interfaces that behave as nominal runtime interfaces.
pub(crate) const STD_INTERFACES: &[&str] = &[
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
    "Disposable",
    "Cloneable",
    "Hashable",
    "Iterable",
    "Iterator",
    "ReadonlyArray",
    "ReadonlyMap",
    "ReadonlySet",
    "ReadonlySetLike",
    "Generator",
    "Constructor",
    "ArrayLike",
    "TypedArrayIterator",
];

/// Names of classes declared in a source file (including exported ones).
pub(crate) fn collect_class_names(source_file: &SourceFile, out: &mut BTreeSet<String>) {
    collect_class_statements(&source_file.statements, out);
}

/// Collects user-defined method names so member reads can apply the language's
/// automatic instance-method binding without changing field reads.
pub(crate) fn collect_method_names(source_file: &SourceFile, out: &mut BTreeSet<String>) {
    collect_method_statements(&source_file.statements, out);
}

fn collect_method_statements(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Class(declaration) => {
                for member in &declaration.members {
                    if let ClassMemberKind::Method(method) = &member.kind {
                        if let Some(name) = class_member_name_text(&method.name) {
                            out.insert(name);
                        }
                    }
                }
            }
            StatementKind::Interface(declaration) => {
                for member in &declaration.members {
                    let name = match &member.kind {
                        InterfaceMemberKind::Method(method)
                        | InterfaceMemberKind::Getter(method)
                        | InterfaceMemberKind::Setter(method) => member_name_text(&method.name),
                        _ => None,
                    };
                    if let Some(name) = name {
                        out.insert(name);
                    }
                }
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_method_statements(std::slice::from_ref(inner.as_ref()), out);
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_method_statements(&namespace.body, out);
            }
            _ => {}
        }
    }
}

fn collect_class_statements(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Class(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_class_statements(std::slice::from_ref(inner.as_ref()), out);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// Names of interfaces declared in a source file, used to decide whether a
/// named type check is a class check or a nominal interface check.
pub(crate) fn collect_interface_names(source_file: &SourceFile, out: &mut BTreeSet<String>) {
    collect_interface_statements(&source_file.statements, out);
}

fn collect_interface_statements(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Interface(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_interface_statements(std::slice::from_ref(inner.as_ref()), out);
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_interface_statements(&namespace.body, out);
            }
            _ => {}
        }
    }
}

/// Collects whether each enum declared in the file is tagged (true) or a
/// constant enum (false). Both qualified and simple names are indexed.
pub(crate) fn collect_enum_categories(source_file: &SourceFile) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    map.insert("IteratorResult".to_owned(), true);
    map.insert("JsonValue".to_owned(), true);
    collect_enum_statements(&source_file.statements, &mut Vec::new(), &mut map);
    map
}

fn collect_enum_statements(
    statements: &[Statement],
    path: &mut Vec<String>,
    map: &mut HashMap<String, bool>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Enum(declaration) => {
                let tagged = declaration.category() == EnumCategory::Tagged;
                map.insert(declaration.name.name.clone(), tagged);
                if !path.is_empty() {
                    let mut qualified = path.join(".");
                    qualified.push('.');
                    qualified.push_str(&declaration.name.name);
                    map.insert(qualified, tagged);
                }
            }
            StatementKind::Export(declaration) => match &declaration.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_enum_statements(std::slice::from_ref(inner.as_ref()), path, map);
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                let saved = path.len();
                for segment in &namespace.name.segments {
                    path.push(segment.name.clone());
                }
                collect_enum_statements(&namespace.body, path, map);
                path.truncate(saved);
            }
            _ => {}
        }
    }
}

/// Names of top-level value bindings that may merge with a namespace.
pub(crate) fn collect_top_level_value_names(source_file: &SourceFile) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_top_level(&source_file.statements, &mut names);
    names
}

fn collect_top_level(statements: &[Statement], names: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Function(declaration) => {
                names.insert(declaration.name.name.clone());
            }
            StatementKind::Class(declaration) => {
                names.insert(declaration.name.name.clone());
            }
            StatementKind::Enum(declaration) => {
                names.insert(declaration.name.name.clone());
            }
            StatementKind::Variable(declaration) => {
                for declarator in &declaration.declarations {
                    collect_pattern_names(&declarator.pattern, names);
                }
            }
            StatementKind::Import(declaration) => {
                if let Some(local) = &declaration.default_import {
                    names.insert(local.name.clone());
                }
                if let Some(local) = &declaration.namespace_import {
                    names.insert(local.name.clone());
                }
                for specifier in &declaration.named_imports {
                    if let Some(local) = &specifier.local {
                        names.insert(local.name.clone());
                    } else if let Some(imported) = specifier.imported.as_identifier() {
                        names.insert(imported.name.clone());
                    }
                }
            }
            StatementKind::Export(declaration) => match &declaration.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_top_level(std::slice::from_ref(inner.as_ref()), names);
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn collect_pattern_names(pattern: &BindingPattern, names: &mut BTreeSet<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            names.insert(identifier.name.clone());
        }
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        collect_pattern_names(pattern, names)
                    }
                    ArrayBindingElement::Rest(rest) => collect_pattern_names(&rest.pattern, names),
                    ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

/// Maps a class member name to text when it is statically nameable.
pub(crate) fn class_member_name_text(name: &MemberName) -> Option<String> {
    member_name_text(name)
}
