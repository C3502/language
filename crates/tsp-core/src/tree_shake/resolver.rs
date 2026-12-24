//! Tree shaking: resolver.

use super::*;

impl Resolver {
    pub(super) fn new(modules: &BTreeMap<PathBuf, SourceFile>) -> Self {
        let keys = modules.keys().cloned().collect::<Vec<_>>();
        let mut normalized = BTreeMap::new();
        for key in &keys {
            normalized.insert(normalize_path(key), key.clone());
        }
        Self { keys, normalized }
    }

    pub(super) fn find_existing(&self, path: &Path) -> Option<PathBuf> {
        if self.keys.iter().any(|key| key == path) {
            return Some(path.to_path_buf());
        }
        self.normalized.get(&normalize_path(path)).cloned()
    }

    pub(super) fn resolve_entry(&self, entry: &Path) -> Option<PathBuf> {
        if let Some(found) = self.find_existing(entry) {
            return Some(found);
        }
        let normalized_entry = normalize_path(entry);
        self.keys
            .iter()
            .find(|key| {
                let key_norm = normalize_path(key);
                key_norm.ends_with(&normalized_entry) || normalized_entry.ends_with(&key_norm)
            })
            .cloned()
    }

    pub(super) fn resolve_specifier(&self, importer: &Path, specifier: &str) -> Option<PathBuf> {
        if !(specifier.starts_with('.') || specifier.starts_with('/')) {
            return self.find_existing(Path::new(specifier));
        }
        let base = importer.parent().unwrap_or_else(|| Path::new(""));
        let candidate = normalize_path(&base.join(specifier));
        let mut candidates = vec![candidate.clone()];
        let mut with_tsp = candidate.clone();
        with_tsp.set_extension("tsp");
        candidates.push(with_tsp);
        candidates.push(candidate.join("index.tsp"));
        for candidate in candidates {
            if let Some(found) = self.find_existing(&candidate) {
                return Some(found);
            }
        }
        None
    }
}

pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

pub(super) fn is_compile_time_specifier(specifier: &str) -> bool {
    specifier == "std/ast" || specifier == "std/types"
}

pub(super) fn is_std_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

pub(super) fn import_has_runtime_bindings(import: &ImportDeclaration) -> bool {
    if import.is_type_only {
        return false;
    }
    import.default_import.is_some()
        || import.namespace_import.is_some()
        || import.named_imports.is_empty()
        || import
            .named_imports
            .iter()
            .any(|specifier| !specifier.is_type_only)
}

pub(super) fn named_export_has_runtime_specifier(specifiers: &[ExportSpecifier]) -> bool {
    specifiers.is_empty() || specifiers.iter().any(|specifier| !specifier.is_type_only)
}

pub(super) fn entity_name_first(name: &EntityName) -> Option<String> {
    name.segments.first().map(|segment| segment.name.clone())
}

pub(super) fn entity_name_last(name: &EntityName) -> Option<String> {
    name.segments.last().map(|segment| segment.name.clone())
}

pub(super) fn type_node_name(node: &TypeNode) -> Option<String> {
    match &node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => entity_name_last(name),
        TypeNodeKind::Parenthesized(inner) => type_node_name(inner),
        TypeNodeKind::Array(_) => Some("Array".to_owned()),
        _ => None,
    }
}

pub(super) fn literal_type_name(expr: &Expression) -> Option<String> {
    match &expr.kind {
        ExpressionKind::IntLiteral(_) => Some("Int".to_owned()),
        ExpressionKind::FloatLiteral(_) => Some("Float".to_owned()),
        ExpressionKind::StringLiteral(_) => Some("String".to_owned()),
        ExpressionKind::BooleanLiteral(_) => Some("Boolean".to_owned()),
        ExpressionKind::ArrayLiteral(_) => Some("Array".to_owned()),
        ExpressionKind::New { callee, .. } => match &callee.kind {
            ExpressionKind::Identifier(identifier) => Some(identifier.name.clone()),
            _ => None,
        },
        ExpressionKind::Parenthesized(inner) => literal_type_name(inner),
        ExpressionKind::As { type_node, .. } => type_node_name(type_node),
        _ => None,
    }
}

pub(super) fn expression_literal_type(expr: &Expression) -> Option<String> {
    literal_type_name(expr)
}

pub(super) fn declaration_names_in_statement(statement: &Statement) -> Vec<String> {
    match &statement.kind {
        StatementKind::Function(function) => non_empty(&function.name.name),
        StatementKind::Class(class) => non_empty(&class.name.name),
        StatementKind::Enum(enum_declaration) => non_empty(&enum_declaration.name.name),
        StatementKind::Interface(interface) => non_empty(&interface.name.name),
        StatementKind::TypeAlias(alias) => non_empty(&alias.name.name),
        StatementKind::Namespace(namespace) => {
            entity_name_first(&namespace.name).into_iter().collect()
        }
        StatementKind::Annotation(annotation) => non_empty(&annotation.name.name),
        StatementKind::Macro(macro_declaration) => non_empty(&macro_declaration.name.name),
        StatementKind::Variable(variable) => variable
            .declarations
            .iter()
            .flat_map(|declarator| binding_pattern_names(&declarator.pattern))
            .collect(),
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                declaration_names_in_statement(inner)
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub(super) fn non_empty(name: &str) -> Vec<String> {
    if name.is_empty() {
        Vec::new()
    } else {
        vec![name.to_owned()]
    }
}

pub(super) fn inner_declaration(statement: &Statement) -> Option<&Statement> {
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                Some(inner.as_ref())
            }
            _ => None,
        },
        _ => Some(statement),
    }
}

pub(super) fn function_declaration(statement: &Statement) -> Option<&FunctionDeclaration> {
    match &inner_declaration(statement)?.kind {
        StatementKind::Function(function) => Some(function),
        _ => None,
    }
}

pub(super) fn class_member_name(member: &ClassMemberKind) -> Option<String> {
    let name = match member {
        ClassMemberKind::Field(field) => &field.name,
        ClassMemberKind::Method(method) => &method.name,
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => &accessor.name,
        _ => return None,
    };
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

pub(super) fn interface_member_name(member: &InterfaceMemberKind) -> Option<String> {
    let name = match member {
        InterfaceMemberKind::Field(field) => &field.name,
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => &method.name,
        _ => return None,
    };
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

pub(super) const PROTOCOL_METHODS: &[&str] = &[
    "add",
    "subtract",
    "multiply",
    "divide",
    "remainder",
    "exponentiate",
    "bitwiseAnd",
    "bitwiseOr",
    "bitwiseXor",
    "leftShift",
    "rightShift",
    "unsignedRightShift",
    "positive",
    "negate",
    "not",
    "bitwiseNot",
    "equals",
    "compareTo",
    "get",
    "set",
    "iterator",
    "next",
    "dispose",
    "hashCode",
    "clone",
    "toString",
];

pub(super) fn is_protocol_method(name: &str) -> bool {
    PROTOCOL_METHODS.contains(&name)
}

pub(super) fn has_compile_time_evaluation(annotations: &[Annotation]) -> bool {
    annotations.iter().any(|annotation| {
        if entity_name_last(&annotation.name).as_deref() != Some("Evaluation") {
            return false;
        }
        let mut compile_time = false;
        let mut runtime = false;
        for argument in &annotation.arguments {
            if let AnnotationArgument::Expression(expression) = argument {
                collect_evaluation_phases(expression, &mut compile_time, &mut runtime);
            }
        }
        compile_time && !runtime
    })
}

pub(super) fn collect_evaluation_phases(
    expression: &Expression,
    compile_time: &mut bool,
    runtime: &mut bool,
) {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => {
            if identifier.name == "CompileTime" {
                *compile_time = true;
            } else if identifier.name == "Runtime" {
                *runtime = true;
            }
        }
        ExpressionKind::Member {
            object, property, ..
        } => {
            if property.name == "CompileTime" {
                *compile_time = true;
            } else if property.name == "Runtime" {
                *runtime = true;
            }
            collect_evaluation_phases(object, compile_time, runtime);
        }
        ExpressionKind::StringLiteral(string) => {
            if string.value == "CompileTime" || string.value == "compile-time" {
                *compile_time = true;
            } else if string.value == "Runtime" || string.value == "runtime" {
                *runtime = true;
            }
        }
        ExpressionKind::Parenthesized(inner) => {
            collect_evaluation_phases(inner, compile_time, runtime)
        }
        _ => {}
    }
}

pub(super) fn class_bases(class: &ClassDeclaration) -> (Vec<String>, bool) {
    let mut bases = Vec::new();
    let mut unknown_base = false;
    if let Some(heritage) = &class.extends {
        match heritage {
            ClassHeritage::Type(node) => {
                if let Some(name) = type_node_name(node) {
                    bases.push(name);
                } else {
                    unknown_base = true;
                }
            }
            ClassHeritage::Expression(expression) => {
                if let ExpressionKind::Identifier(identifier) = &expression.kind {
                    bases.push(identifier.name.clone());
                } else {
                    unknown_base = true;
                }
            }
        }
    }
    for interface in &class.implements {
        if let Some(name) = type_node_name(interface) {
            bases.push(name);
        } else {
            unknown_base = true;
        }
    }
    (bases, unknown_base)
}

pub(super) fn collect_top_level_info(
    path: PathBuf,
    file: SourceFile,
    resolver: &Resolver,
) -> ModuleInfo {
    let mut exports: BTreeMap<String, ExportDef> = BTreeMap::new();
    let mut stars = Vec::new();
    let mut imports: BTreeMap<String, ImportBinding> = BTreeMap::new();
    let mut function_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut classes: BTreeMap<String, ClassInfo> = BTreeMap::new();
    let mut interfaces: BTreeMap<String, InterfaceInfo> = BTreeMap::new();
    let mut top_var_types: BTreeMap<String, String> = BTreeMap::new();
    let mut dependencies: Vec<(usize, Option<PathBuf>)> = Vec::new();

    for (index, statement) in file.statements.iter().enumerate() {
        match &statement.kind {
            StatementKind::Import(import) => {
                let target = resolver.resolve_specifier(&path, &import.source.value);
                let compile_time = is_compile_time_specifier(&import.source.value);
                if import_has_runtime_bindings(import) && !compile_time {
                    dependencies.push((index, target.clone()));
                }
                if !import_has_runtime_bindings(import) || compile_time {
                    continue;
                }
                if let Some(default_import) = &import.default_import {
                    imports.insert(
                        default_import.name.clone(),
                        ImportBinding {
                            imported: "default".to_owned(),
                            target: target.clone(),
                            is_namespace: false,
                        },
                    );
                }
                if let Some(namespace_import) = &import.namespace_import {
                    imports.insert(
                        namespace_import.name.clone(),
                        ImportBinding {
                            imported: String::new(),
                            target: target.clone(),
                            is_namespace: true,
                        },
                    );
                }
                for specifier in &import.named_imports {
                    if specifier.is_type_only {
                        continue;
                    }
                    let imported = module_export_name(&specifier.imported);
                    let local = specifier
                        .local
                        .as_ref()
                        .map(|identifier| identifier.name.clone())
                        .unwrap_or_else(|| imported.clone());
                    imports.insert(
                        local,
                        ImportBinding {
                            imported,
                            target: target.clone(),
                            is_namespace: false,
                        },
                    );
                }
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) => {
                    record_declaration(
                        index,
                        inner,
                        &mut function_groups,
                        &mut classes,
                        &mut interfaces,
                        &mut top_var_types,
                    );
                    for name in declaration_names_in_statement(inner) {
                        exports.insert(name.clone(), ExportDef::Local(name));
                    }
                }
                ExportKind::DefaultDeclaration(inner) => {
                    record_declaration(
                        index,
                        inner,
                        &mut function_groups,
                        &mut classes,
                        &mut interfaces,
                        &mut top_var_types,
                    );
                    let names = declaration_names_in_statement(inner);
                    if let Some(name) = names.first() {
                        exports.insert("default".to_owned(), ExportDef::Local(name.clone()));
                    } else {
                        exports.insert("default".to_owned(), ExportDef::LocalStatement(index));
                    }
                }
                ExportKind::DefaultExpression(_) => {
                    exports.insert("default".to_owned(), ExportDef::DefaultExpr(index));
                }
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source,
                } => {
                    if *is_type_only {
                        continue;
                    }
                    if let Some(source) = source {
                        let target = resolver.resolve_specifier(&path, &source.value);
                        if named_export_has_runtime_specifier(specifiers)
                            && !is_compile_time_specifier(&source.value)
                        {
                            dependencies.push((index, target));
                        }
                        for specifier in specifiers {
                            if specifier.is_type_only {
                                continue;
                            }
                            let imported = module_export_name(&specifier.local);
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| imported.clone());
                            exports.insert(
                                exported,
                                ExportDef::ReexportNamed {
                                    source: source.value.clone(),
                                    imported,
                                },
                            );
                        }
                    } else {
                        for specifier in specifiers {
                            if specifier.is_type_only {
                                continue;
                            }
                            let local = module_export_name(&specifier.local);
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| local.clone());
                            exports.insert(exported, ExportDef::Local(local));
                        }
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace,
                    source,
                } => {
                    if *is_type_only {
                        continue;
                    }
                    let target = resolver.resolve_specifier(&path, &source.value);
                    if !is_compile_time_specifier(&source.value) {
                        dependencies.push((index, target));
                    }
                    if let Some(namespace) = namespace {
                        let exported = module_export_name(namespace);
                        exports.insert(
                            exported,
                            ExportDef::ReexportNamespace {
                                source: source.value.clone(),
                            },
                        );
                    } else {
                        stars.push(StarExport {
                            statement: index,
                            source: source.value.clone(),
                        });
                    }
                }
            },
            _ => {
                record_declaration(
                    index,
                    statement,
                    &mut function_groups,
                    &mut classes,
                    &mut interfaces,
                    &mut top_var_types,
                );
            }
        }
    }

    ModuleInfo {
        path,
        file,
        exports,
        stars,
        imports,
        function_groups,
        classes,
        interfaces,
        top_var_types,
        dependencies,
        direct_side_effects: false,
        side_effectful: false,
        stmt_impure: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record_declaration(
    index: usize,
    statement: &Statement,
    function_groups: &mut BTreeMap<String, Vec<usize>>,
    classes: &mut BTreeMap<String, ClassInfo>,
    interfaces: &mut BTreeMap<String, InterfaceInfo>,
    top_var_types: &mut BTreeMap<String, String>,
) {
    match &statement.kind {
        StatementKind::Function(function) => {
            if !function.name.name.is_empty() {
                function_groups
                    .entry(function.name.name.clone())
                    .or_default()
                    .push(index);
            }
        }
        StatementKind::Class(class) => {
            if !class.name.name.is_empty() {
                let members = class
                    .members
                    .iter()
                    .filter_map(|member| class_member_name(&member.kind))
                    .collect::<BTreeSet<_>>();
                let (bases, unknown_base) = class_bases(class);
                classes.insert(
                    class.name.name.clone(),
                    ClassInfo {
                        bases,
                        unknown_base,
                        members,
                    },
                );
            }
        }
        StatementKind::Enum(_) => {}
        StatementKind::Interface(interface) => {
            if !interface.name.name.is_empty() {
                let members = interface
                    .members
                    .iter()
                    .filter_map(|member| interface_member_name(&member.kind))
                    .collect::<BTreeSet<_>>();
                let bases = interface
                    .extends
                    .iter()
                    .filter_map(type_node_name)
                    .collect::<Vec<_>>();
                interfaces.insert(
                    interface.name.name.clone(),
                    InterfaceInfo { bases, members },
                );
            }
        }
        StatementKind::TypeAlias(_)
        | StatementKind::Namespace(_)
        | StatementKind::Annotation(_)
        | StatementKind::Macro(_) => {}
        StatementKind::Variable(variable) => {
            for declarator in &variable.declarations {
                let type_name = declarator
                    .type_node
                    .as_ref()
                    .and_then(type_node_name)
                    .or_else(|| {
                        declarator
                            .initializer
                            .as_ref()
                            .and_then(expression_literal_type)
                    });
                for name in binding_pattern_names(&declarator.pattern) {
                    if let Some(type_name) = &type_name {
                        top_var_types.insert(name, type_name.clone());
                    }
                }
            }
        }
        _ => {}
    }
}
