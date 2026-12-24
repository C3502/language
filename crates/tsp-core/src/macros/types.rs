//! Macros: types.

use super::*;

impl MacroTypeBindings {
    pub(crate) fn from_statements(statements: &[Statement]) -> Self {
        let mut types = Self::default();
        types.collect(statements, "");
        types
    }

    pub(crate) fn for_imports(
        statements: &[Statement],
        reexports: HashMap<String, std::rc::Rc<HashMap<String, EvaluatorTypeOrigin>>>,
    ) -> Self {
        let mut types = Self {
            reexports,
            ..Self::default()
        };
        types.collect(statements, "");
        types
    }

    pub(crate) fn declared_name(&self, span: Span) -> Option<&str> {
        self.declarations.get(&span).map(String::as_str)
    }

    pub(super) fn collect(&mut self, statements: &[Statement], prefix: &str) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Import(import) => self.collect_import(import, prefix),
                StatementKind::Class(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::Interface(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::Enum(declaration) => {
                    self.collect_local(prefix, &declaration.name.name);
                }
                StatementKind::TypeAlias(alias) => {
                    let name = qualify_type_binding_name(prefix, &alias.name.name);
                    self.declarations.insert(alias.name.span, name.clone());
                    self.declarations.insert(statement.span, name.clone());
                    self.aliases.entry(name).or_insert_with(|| alias.clone());
                }
                StatementKind::Namespace(namespace) => {
                    let name = entity_name_path(&namespace.name);
                    if let Some(first) = namespace.name.segments.first() {
                        self.collect_local(prefix, &first.name);
                    }
                    self.collect(&namespace.body, &qualify_type_binding_name(prefix, &name));
                }
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(declaration)
                    | ExportKind::DefaultDeclaration(declaration) => {
                        self.collect(std::slice::from_ref(declaration), prefix);
                    }
                    _ => {}
                },
                StatementKind::DeclareGlobal(global) => self.collect(&global.body, prefix),
                _ => {}
            }
        }
    }

    pub(super) fn collect_local(&mut self, prefix: &str, name: &str) {
        self.named
            .entry(qualify_type_binding_name(prefix, name))
            .or_insert(None);
    }

    pub(super) fn collect_import(&mut self, import: &ImportDeclaration, prefix: &str) {
        let source = import.source.value.as_str();
        if let Some(namespace) = &import.namespace_import {
            let local = qualify_type_binding_name(prefix, &namespace.name);
            self.namespaces.insert(local.clone(), source.to_owned());
            self.named.insert(local, None);
        }
        if let Some(default) = &import.default_import {
            self.collect_local(prefix, &default.name);
            if let Some(origin) = self
                .reexports
                .get(source)
                .and_then(|exports| exports.get("default"))
            {
                self.imported
                    .insert(qualify_type_binding_name(prefix, &default.name), *origin);
            }
        }
        for specifier in &import.named_imports {
            let name = module_export_name(&specifier.imported);
            let canonical = self.imported_type(source, &name);
            if canonical.is_some() || crate::stdlib::export_has_type(source, &name) != Some(false) {
                let local = specifier.local.as_ref().map_or(&name, |local| &local.name);
                let local = qualify_type_binding_name(prefix, local);
                if let Some(origin) = self
                    .reexports
                    .get(source)
                    .and_then(|exports| exports.get(&name))
                {
                    self.imported.insert(local.clone(), *origin);
                }
                self.named.insert(local, canonical);
            }
        }
    }

    pub(super) fn imported_type(&self, source: &str, name: &str) -> Option<&'static str> {
        standard_macro_type_name(source, name).or_else(|| {
            match self.reexports.get(source)?.get(name)? {
                EvaluatorTypeOrigin::Standard(name) => Some(*name),
                _ => None,
            }
        })
    }

    pub(crate) fn resolve(&self, type_node: &TypeNode) -> Option<&'static str> {
        self.resolve_inner(type_node, "", &mut HashSet::new())
    }

    pub(super) fn resolve_inner(
        &self,
        type_node: &TypeNode,
        scope: &str,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.resolve_name(&name.name, scope, visiting),
            TypeNodeKind::Qualified { name, .. } => {
                self.resolve_name(&entity_name_path(name), scope, visiting)
            }
            TypeNodeKind::Parenthesized(inner) => self.resolve_inner(inner, scope, visiting),
            _ => None,
        }
    }

    pub(super) fn resolve_name(
        &self,
        name: &str,
        scope: &str,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        match self.lookup(name, scope)? {
            MacroTypeBinding::Standard(name) => Some(name),
            MacroTypeBinding::Alias(qualified, alias) => alias
                .alias_type()
                .and_then(|type_node| self.resolve_alias(qualified, type_node, visiting)),
            _ => None,
        }
    }

    pub(crate) fn lookup(&self, name: &str, mut scope: &str) -> Option<MacroTypeBinding<'_>> {
        loop {
            let qualified = qualify_type_binding_name(scope, name);
            if let Some((qualified, alias)) = self.aliases.get_key_value(&qualified) {
                return Some(MacroTypeBinding::Alias(qualified, alias));
            }
            if let Some(origin) = self.imported.get(&qualified) {
                return Some((*origin).into());
            }
            if let Some((namespace, export)) = qualified.rsplit_once('.') {
                if let Some(source) = self.namespaces.get(namespace) {
                    if let Some(origin) = self
                        .reexports
                        .get(source)
                        .and_then(|exports| exports.get(export))
                    {
                        return Some((*origin).into());
                    }
                    return self
                        .imported_type(source, export)
                        .map(MacroTypeBinding::Standard);
                }
            }
            if let Some(canonical) = self.named.get(&qualified) {
                return canonical.map(MacroTypeBinding::Standard);
            }
            if scope.is_empty() {
                return canonical_prelude_type_name(name).map(MacroTypeBinding::Standard);
            }
            scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
    }

    pub(super) fn resolve_alias(
        &self,
        name: &str,
        alias: &TypeNode,
        visiting: &mut HashSet<String>,
    ) -> Option<&'static str> {
        if !visiting.insert(name.to_owned()) {
            return None;
        }
        let scope = name.rsplit_once('.').map_or("", |(scope, _)| scope);
        let result = self.resolve_inner(alias, scope, visiting);
        visiting.remove(name);
        result
    }
}

impl From<EvaluatorTypeOrigin> for MacroTypeBinding<'_> {
    fn from(origin: EvaluatorTypeOrigin) -> Self {
        match origin {
            EvaluatorTypeOrigin::Standard(name) => Self::Standard(name),
            EvaluatorTypeOrigin::Declaration { module, span } => Self::External(module, span),
        }
    }
}

pub(crate) fn standard_macro_type_name(source: &str, name: &str) -> Option<&'static str> {
    match source {
        "std" => canonical_prelude_type_name(name).or_else(|| {
            matches!(name, "Optional" | "Nullable" | "Nullish")
                .then(|| crate::stdlib::export(source, name).map(|export| export.name))
                .flatten()
        }),
        "std/collections" if matches!(name, "Array" | "ReadonlyArray") => {
            crate::stdlib::export(source, name).map(|export| export.name)
        }
        "std/ast" => crate::stdlib::export(source, name)
            .filter(|export| is_ast_type_name(export.name))
            .map(|export| export.name),
        _ => None,
    }
}

pub(super) fn canonical_prelude_type_name(name: &str) -> Option<&'static str> {
    if !crate::stdlib::PRELUDE_TYPES.contains(&name) {
        return None;
    }
    let module = crate::project::standard_declaration_module("std")?;
    let crate::project::LinkedType::Class { canonical, .. } =
        module.exports.get(name)?.ty.as_ref()?
    else {
        return None;
    };
    crate::project::std_prelude_class_name(canonical)
}

pub(super) fn qualify_type_binding_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

pub(super) fn entity_name_path(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

pub(crate) fn static_type_module_edges(file: &SourceFile) -> Vec<String> {
    collect_static_module_edges(file)
        .into_iter()
        .map(|edge| edge.specifier)
        .collect()
}

pub(super) fn collect_static_module_edges(source_file: &SourceFile) -> Vec<StaticModuleEdge> {
    let mut edges = Vec::new();
    collect_static_module_edges_from_statements(
        &source_file.statements,
        &mut edges,
        &mut HashSet::new(),
    );
    edges
}

pub(super) fn collect_static_module_edges_from_statements(
    statements: &[Statement],
    edges: &mut Vec<StaticModuleEdge>,
    seen: &mut HashSet<String>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => push_static_module_edge(&import.source, edges, seen),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Named {
                    source: Some(source),
                    ..
                }
                | ExportKind::All { source, .. } => push_static_module_edge(source, edges, seen),
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_static_module_edges_from_statements(
                        std::slice::from_ref(declaration),
                        edges,
                        seen,
                    )
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                collect_static_module_edges_from_statements(&namespace.body, edges, seen)
            }
            StatementKind::DeclareGlobal(global) => {
                collect_static_module_edges_from_statements(&global.body, edges, seen)
            }
            _ => {}
        }
    }
}

pub(super) fn push_static_module_edge(
    source: &StringLiteral,
    edges: &mut Vec<StaticModuleEdge>,
    seen: &mut HashSet<String>,
) {
    if seen.insert(source.value.clone()) {
        edges.push(StaticModuleEdge {
            specifier: source.value.clone(),
            span: source.span,
        });
    }
}

pub(super) fn is_standard_library_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

pub(super) fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./")
        || specifier.starts_with("../")
        || Path::new(specifier).is_absolute()
}

pub(super) fn resolve_relative_module_path(base_file: &Path, specifier: &str) -> Option<PathBuf> {
    crate::project::module_candidates(base_file, specifier)
        .into_iter()
        .find(|candidate| candidate.is_file())
        .map(|candidate| normalized_absolute_path(&candidate))
}

pub(super) fn normalized_absolute_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

pub(super) fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(super) fn declaration_name(statement: &Statement) -> Option<&str> {
    match &statement.kind {
        StatementKind::Function(declaration) => Some(&declaration.name.name),
        StatementKind::Class(declaration) => Some(&declaration.name.name),
        StatementKind::Interface(declaration) => Some(&declaration.name.name),
        StatementKind::Enum(declaration) => Some(&declaration.name.name),
        StatementKind::TypeAlias(declaration) => Some(&declaration.name.name),
        StatementKind::Namespace(declaration) => declaration
            .name
            .segments
            .last()
            .map(|name| name.name.as_str()),
        StatementKind::Annotation(declaration) => Some(&declaration.name.name),
        StatementKind::Macro(declaration) => Some(&declaration.name.name),
        _ => None,
    }
}
