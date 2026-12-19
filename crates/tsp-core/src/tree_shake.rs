//! Stage 2 unified mid-end tree shaking pass.
//!
//! The pass runs after macro expansion and name/type resolution and before any
//! backend code generation. It is deliberately conservative: anything that may
//! have an observable side effect or may trigger a Trap is retained.

use crate::ast::*;
use crate::span::Span;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeShakeRoots {
    /// Keep the entry module's public exports and top-level side effects
    /// (suitable for JS ESM module outputs).
    EntryExportsAndSideEffects,
    /// Keep only the entry module's top-level side effects (suitable for
    /// standalone executables such as Native binaries).
    EntrySideEffectsOnly,
}

/// Tree-shake a single macro-expanded source file.
pub fn tree_shake_file(source_file: &SourceFile, roots: TreeShakeRoots) -> SourceFile {
    let path = PathBuf::from("<tree-shake-file>");
    let mut modules = BTreeMap::new();
    modules.insert(path.clone(), source_file.clone());
    let shaken = shake_project(&path, &modules, roots);
    shaken
        .get(&path)
        .cloned()
        .unwrap_or_else(|| source_file.clone())
}

/// Tree-shake a multi-file module graph.
///
/// `entry` is the entry module path and `modules` maps module paths to their
/// macro-expanded `SourceFile`s. Pure modules that are completely unreachable
/// are removed from the returned map.
pub fn tree_shake_project(
    entry: &Path,
    modules: &BTreeMap<PathBuf, SourceFile>,
    roots: TreeShakeRoots,
) -> BTreeMap<PathBuf, SourceFile> {
    shake_project(entry, modules, roots)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ArgInfo {
    Known(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CallSite {
    arg_count: usize,
    args: Vec<ArgInfo>,
    has_spread: bool,
}

#[derive(Debug, Clone)]
enum ExportDef {
    Local(String),
    LocalStatement(usize),
    DefaultExpr(usize),
    ReexportNamed { source: String, imported: String },
    ReexportNamespace { source: String },
}

#[derive(Debug, Clone)]
struct StarExport {
    statement: usize,
    source: String,
}

#[derive(Debug, Clone)]
struct ImportBinding {
    imported: String,
    target: Option<PathBuf>,
    is_namespace: bool,
}

#[derive(Debug, Clone)]
struct ClassInfo {
    bases: Vec<String>,
    unknown_base: bool,
    members: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct InterfaceInfo {
    bases: Vec<String>,
    members: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct ModuleInfo {
    path: PathBuf,
    file: SourceFile,
    exports: BTreeMap<String, ExportDef>,
    stars: Vec<StarExport>,
    imports: BTreeMap<String, ImportBinding>,
    function_groups: BTreeMap<String, Vec<usize>>,
    classes: BTreeMap<String, ClassInfo>,
    interfaces: BTreeMap<String, InterfaceInfo>,
    top_var_types: BTreeMap<String, String>,
    dependencies: Vec<(usize, Option<PathBuf>)>,
    direct_side_effects: bool,
    side_effectful: bool,
    stmt_impure: Vec<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ShakeState {
    active_modules: BTreeSet<PathBuf>,
    requested_exports: BTreeSet<(PathBuf, String)>,
    all_exports: BTreeSet<PathBuf>,
    referenced_names: BTreeSet<(PathBuf, String)>,
    plain_refs: BTreeSet<(PathBuf, String)>,
    value_refs: BTreeSet<(PathBuf, String)>,
    namespace_opaque: BTreeSet<(PathBuf, String)>,
    namespace_members: BTreeMap<(PathBuf, String), BTreeSet<String>>,
    member_names: BTreeSet<String>,
    member_receivers: BTreeSet<(PathBuf, String, String)>,
    call_sites: BTreeMap<(PathBuf, String), Vec<CallSite>>,
    dynamic_imports: BTreeSet<(PathBuf, String)>,
    dynamic_import_unknown: BTreeSet<PathBuf>,
    star_used: BTreeSet<(PathBuf, usize)>,
    active_extra: BTreeSet<(PathBuf, usize)>,
}

#[derive(Clone, Debug)]
struct Resolver {
    keys: Vec<PathBuf>,
    normalized: BTreeMap<PathBuf, PathBuf>,
}

impl Resolver {
    fn new(modules: &BTreeMap<PathBuf, SourceFile>) -> Self {
        let keys = modules.keys().cloned().collect::<Vec<_>>();
        let mut normalized = BTreeMap::new();
        for key in &keys {
            normalized.insert(normalize_path(key), key.clone());
        }
        Self { keys, normalized }
    }

    fn find_existing(&self, path: &Path) -> Option<PathBuf> {
        if self.keys.iter().any(|key| key == path) {
            return Some(path.to_path_buf());
        }
        self.normalized.get(&normalize_path(path)).cloned()
    }

    fn resolve_entry(&self, entry: &Path) -> Option<PathBuf> {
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

    fn resolve_specifier(&self, importer: &Path, specifier: &str) -> Option<PathBuf> {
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

fn normalize_path(path: &Path) -> PathBuf {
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

fn is_compile_time_specifier(specifier: &str) -> bool {
    specifier == "std/ast" || specifier == "std/types"
}

fn is_std_specifier(specifier: &str) -> bool {
    specifier == "std" || specifier.starts_with("std/")
}

fn import_has_runtime_bindings(import: &ImportDeclaration) -> bool {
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

fn named_export_has_runtime_specifier(specifiers: &[ExportSpecifier]) -> bool {
    specifiers.is_empty() || specifiers.iter().any(|specifier| !specifier.is_type_only)
}

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn binding_pattern_names(pattern: &BindingPattern) -> Vec<String> {
    let mut names = Vec::new();
    collect_binding_pattern_names(pattern, &mut names);
    names
}

fn collect_binding_pattern_names(pattern: &BindingPattern, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_pattern_names(pattern, names)
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        collect_binding_pattern_names(&rest.pattern, names)
                    }
                }
            }
        }
    }
}

fn entity_name_first(name: &EntityName) -> Option<String> {
    name.segments.first().map(|segment| segment.name.clone())
}

fn entity_name_last(name: &EntityName) -> Option<String> {
    name.segments.last().map(|segment| segment.name.clone())
}

fn type_node_name(node: &TypeNode) -> Option<String> {
    match &node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => entity_name_last(name),
        TypeNodeKind::Parenthesized(inner) => type_node_name(inner),
        TypeNodeKind::Array(_) => Some("Array".to_owned()),
        _ => None,
    }
}

fn literal_type_name(expr: &Expression) -> Option<String> {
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

fn expression_literal_type(expr: &Expression) -> Option<String> {
    literal_type_name(expr)
}

fn declaration_names_in_statement(statement: &Statement) -> Vec<String> {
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

fn non_empty(name: &str) -> Vec<String> {
    if name.is_empty() {
        Vec::new()
    } else {
        vec![name.to_owned()]
    }
}

fn inner_declaration(statement: &Statement) -> Option<&Statement> {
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

fn function_declaration(statement: &Statement) -> Option<&FunctionDeclaration> {
    match &inner_declaration(statement)?.kind {
        StatementKind::Function(function) => Some(function),
        _ => None,
    }
}

fn class_member_name(member: &ClassMemberKind) -> Option<String> {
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

fn interface_member_name(member: &InterfaceMemberKind) -> Option<String> {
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

const PROTOCOL_METHODS: &[&str] = &[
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

fn is_protocol_method(name: &str) -> bool {
    PROTOCOL_METHODS.contains(&name)
}

fn has_compile_time_evaluation(annotations: &[Annotation]) -> bool {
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

fn collect_evaluation_phases(expression: &Expression, compile_time: &mut bool, runtime: &mut bool) {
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

fn class_bases(class: &ClassDeclaration) -> (Vec<String>, bool) {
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

fn collect_top_level_info(path: PathBuf, file: SourceFile, resolver: &Resolver) -> ModuleInfo {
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
fn record_declaration(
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

struct PurityEnv<'a> {
    info: &'a ModuleInfo,
    fn_purity: &'a BTreeMap<(PathBuf, String), bool>,
    scopes: Vec<HashMap<String, String>>,
}

impl<'a> PurityEnv<'a> {
    fn new(info: &'a ModuleInfo, fn_purity: &'a BTreeMap<(PathBuf, String), bool>) -> Self {
        Self {
            info,
            fn_purity,
            scopes: Vec::new(),
        }
    }

    fn lookup_type(&self, name: &str) -> Option<&str> {
        for scope in self.scopes.iter().rev() {
            if let Some(found) = scope.get(name) {
                return Some(found.as_str());
            }
        }
        self.info.top_var_types.get(name).map(String::as_str)
    }

    fn function_is_pure(&self, name: &str) -> bool {
        if self
            .fn_purity
            .get(&(self.info.path.clone(), name.to_owned()))
            .copied()
            .unwrap_or(false)
        {
            return true;
        }
        if let Some(binding) = self.info.imports.get(name) {
            if let Some(target) = &binding.target {
                if !binding.is_namespace
                    && self
                        .fn_purity
                        .get(&(target.clone(), binding.imported.clone()))
                        .copied()
                        .unwrap_or(false)
                {
                    return true;
                }
            }
        }
        false
    }

    fn call_is_pure(&self, callee: &Expression) -> bool {
        match &callee.kind {
            ExpressionKind::Identifier(identifier) => {
                self.function_is_pure(&identifier.name)
                    || matches!(
                        identifier.name.as_str(),
                        "Boolean" | "Number" | "parseFloat" | "parseInt" | "isNaN" | "isFinite"
                    )
            }
            ExpressionKind::Member {
                object, property, ..
            } => match &object.kind {
                ExpressionKind::Identifier(identifier) => match identifier.name.as_str() {
                    "Math" => true,
                    "Number" => matches!(
                        property.name.as_str(),
                        "isFinite"
                            | "isNaN"
                            | "isInteger"
                            | "isSafeInteger"
                            | "parseFloat"
                            | "parseInt"
                    ),
                    "String" => matches!(property.name.as_str(), "fromCharCode" | "fromCodePoint"),
                    "Array" => property.name == "isArray",
                    namespace => {
                        if let Some(binding) = self.info.imports.get(namespace) {
                            if binding.is_namespace {
                                if let Some(target) = &binding.target {
                                    return self
                                        .fn_purity
                                        .get(&(target.clone(), property.name.clone()))
                                        .copied()
                                        .unwrap_or(false);
                                }
                            }
                        }
                        false
                    }
                },
                _ => false,
            },
            ExpressionKind::Parenthesized(inner) => self.call_is_pure(inner),
            _ => false,
        }
    }

    fn may_be_integer(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::IntLiteral(_) => true,
            ExpressionKind::FloatLiteral(_) => false,
            ExpressionKind::Identifier(identifier) => self
                .lookup_type(&identifier.name)
                .is_some_and(|name| name == "Int" || name.starts_with("Int.")),
            ExpressionKind::Parenthesized(inner) => self.may_be_integer(inner),
            ExpressionKind::As { type_node, .. } => type_node_name(type_node)
                .is_some_and(|name| name == "Int" || name.starts_with("Int.")),
            ExpressionKind::Unary { operand, .. } => self.may_be_integer(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.may_be_integer(left) && self.may_be_integer(right)
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => self.may_be_integer(when_true) && self.may_be_integer(when_false),
            _ => false,
        }
    }

    fn known_integer_value(&self, expression: &Expression) -> Option<i64> {
        match &expression.kind {
            ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<i64>().ok(),
            ExpressionKind::Parenthesized(inner) => self.known_integer_value(inner),
            ExpressionKind::Unary { operator, operand } => {
                let value = self.known_integer_value(operand)?;
                match operator {
                    UnaryOperator::Positive => Some(value),
                    UnaryOperator::Negate => value.checked_neg(),
                    UnaryOperator::BitwiseNot => Some(!value),
                    _ => None,
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.known_integer_value(left)?;
                let right = self.known_integer_value(right)?;
                match operator {
                    BinaryOperator::Add => left.checked_add(right),
                    BinaryOperator::Subtract => left.checked_sub(right),
                    BinaryOperator::Multiply => left.checked_mul(right),
                    BinaryOperator::Divide if right != 0 => left.checked_div(right),
                    BinaryOperator::Remainder if right != 0 => left.checked_rem(right),
                    BinaryOperator::Exponent if right >= 0 => {
                        left.checked_pow(u32::try_from(right).ok()?)
                    }
                    BinaryOperator::BitwiseAnd => Some(left & right),
                    BinaryOperator::BitwiseOr => Some(left | right),
                    BinaryOperator::BitwiseXor => Some(left ^ right),
                    BinaryOperator::ShiftLeft if (0..64).contains(&right) => {
                        Some(left << (right as u32))
                    }
                    BinaryOperator::ShiftRight if (0..64).contains(&right) => {
                        Some(left >> (right as u32))
                    }
                    BinaryOperator::UnsignedShiftRight if (0..64).contains(&right) => {
                        Some(((left as u64) >> (right as u32)) as i64)
                    }
                    _ => None,
                }
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let when_true = self.known_integer_value(when_true)?;
                (self.known_integer_value(when_false)? == when_true).then_some(when_true)
            }
            _ => None,
        }
    }

    fn integer_operation_is_proven_safe(
        &self,
        operator: BinaryOperator,
        left: &Expression,
        right: &Expression,
    ) -> bool {
        let Some(left) = self.known_integer_value(left) else {
            return false;
        };
        let Some(right) = self.known_integer_value(right) else {
            return false;
        };
        match operator {
            BinaryOperator::Add => left.checked_add(right).is_some(),
            BinaryOperator::Subtract => left.checked_sub(right).is_some(),
            BinaryOperator::Multiply => left.checked_mul(right).is_some(),
            BinaryOperator::Divide | BinaryOperator::Remainder => {
                right != 0 && left.checked_div(right).is_some()
            }
            BinaryOperator::Exponent => {
                right >= 0
                    && u32::try_from(right)
                        .ok()
                        .and_then(|exponent| left.checked_pow(exponent))
                        .is_some()
            }
            _ => true,
        }
    }

    fn static_array_index_pure(&mut self, object: &Expression, index: &Expression) -> bool {
        let index_value = match &index.kind {
            ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<usize>().ok(),
            ExpressionKind::Parenthesized(inner) => match &inner.kind {
                ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<usize>().ok(),
                _ => None,
            },
            _ => None,
        };
        let Some(index_value) = index_value else {
            return false;
        };
        match &object.kind {
            ExpressionKind::ArrayLiteral(elements) => {
                if index_value >= elements.len() {
                    return false;
                }
                match &elements[index_value] {
                    ArrayElement::Expression(expression) => self.expr_pure(expression),
                    ArrayElement::Hole => true,
                    ArrayElement::Spread(_) => false,
                }
            }
            ExpressionKind::StringLiteral(string) => index_value < string.value.chars().count(),
            ExpressionKind::Parenthesized(inner) => self.static_array_index_pure(inner, index),
            _ => false,
        }
    }

    fn expr_pure(&mut self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::Identifier(_)
            | ExpressionKind::This
            | ExpressionKind::Super
            | ExpressionKind::Arrow(_)
            | ExpressionKind::Function(_)
            | ExpressionKind::Quote(_)
            | ExpressionKind::Annotation(_) => true,
            ExpressionKind::Parenthesized(inner) => self.expr_pure(inner),
            ExpressionKind::ArrayLiteral(elements) => {
                elements.iter().all(|element| match element {
                    ArrayElement::Expression(expression) => self.expr_pure(expression),
                    ArrayElement::Hole => true,
                    ArrayElement::Spread(_) => false,
                })
            }
            ExpressionKind::Unary { operator, operand } => {
                if !self.expr_pure(operand) {
                    return false;
                }
                if self.may_be_integer(operand) && matches!(operator, UnaryOperator::Negate) {
                    return self
                        .known_integer_value(operand)
                        .and_then(i64::checked_neg)
                        .is_some();
                }
                true
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                if !self.expr_pure(left) || !self.expr_pure(right) {
                    return false;
                }
                if self.may_be_integer(left) && self.may_be_integer(right) {
                    return match operator {
                        BinaryOperator::Add
                        | BinaryOperator::Subtract
                        | BinaryOperator::Multiply
                        | BinaryOperator::Divide
                        | BinaryOperator::Remainder
                        | BinaryOperator::Exponent => {
                            self.integer_operation_is_proven_safe(*operator, left, right)
                        }
                        _ => true,
                    };
                }
                true
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expr_pure(condition) && self.expr_pure(when_true) && self.expr_pure(when_false)
            }
            ExpressionKind::Call {
                callee,
                type_arguments: _,
                arguments,
                trailing_closure,
                ..
            } => {
                if !self.call_is_pure(callee) {
                    return false;
                }
                if trailing_closure.is_some() {
                    return false;
                }
                arguments.iter().all(|argument| match argument {
                    CallArgument::Expression(expression) => self.expr_pure(expression),
                    CallArgument::Spread(_) => false,
                })
            }
            ExpressionKind::Member {
                object, property, ..
            } => match &object.kind {
                ExpressionKind::Identifier(identifier) => match identifier.name.as_str() {
                    "Math" => true,
                    "Number" => matches!(
                        property.name.as_str(),
                        "MAX_VALUE"
                            | "MIN_VALUE"
                            | "EPSILON"
                            | "MAX_SAFE_INTEGER"
                            | "MIN_SAFE_INTEGER"
                            | "POSITIVE_INFINITY"
                            | "NEGATIVE_INFINITY"
                            | "NaN"
                    ),
                    _ => false,
                },
                _ => false,
            },
            ExpressionKind::Index { object, index, .. } => {
                self.expr_pure(object) && self.static_array_index_pure(object, index)
            }
            ExpressionKind::Template(template) => template
                .expressions
                .iter()
                .all(|expression| self.expr_pure(expression)),
            ExpressionKind::InstanceOf { value, .. } => self.expr_pure(value),
            ExpressionKind::As { .. } => false,
            ExpressionKind::Update { .. }
            | ExpressionKind::Assignment { .. }
            | ExpressionKind::Await(_)
            | ExpressionKind::Yield(_)
            | ExpressionKind::Import(_)
            | ExpressionKind::New { .. } => false,
            ExpressionKind::Class(class) => self.class_expression_pure(class),
            ExpressionKind::Match(match_expression) => {
                if !self.expr_pure(&match_expression.subject) {
                    return false;
                }
                match_expression.arms.iter().all(|arm| {
                    let guard_pure = arm
                        .guard
                        .as_ref()
                        .map(|guard| self.expr_pure(guard))
                        .unwrap_or(true);
                    if !guard_pure {
                        return false;
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.expr_pure(expression),
                        MatchArmBody::Block(block) => self.block_pure(block),
                    }
                })
            }
        }
    }

    fn class_definition_pure(&mut self, class: &ClassDeclaration) -> bool {
        if let Some(ClassHeritage::Expression(expression)) = &class.extends {
            if !self.expr_pure(expression) {
                return false;
            }
        }
        for member in &class.members {
            if let Some(computed) = member.kind.computed_name() {
                if !self.expr_pure(computed) {
                    return false;
                }
            }
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    if let Some(initializer) = &field.initializer {
                        if !self.expr_pure(initializer) {
                            return false;
                        }
                    }
                }
                ClassMemberKind::StaticBlock(block) if !self.block_pure(&block.body) => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    fn class_expression_pure(&mut self, class: &ClassExpression) -> bool {
        if let Some(ClassHeritage::Expression(expression)) = &class.extends {
            if !self.expr_pure(expression) {
                return false;
            }
        }
        for member in &class.members {
            if let Some(computed) = member.kind.computed_name() {
                if !self.expr_pure(computed) {
                    return false;
                }
            }
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    if let Some(initializer) = &field.initializer {
                        if !self.expr_pure(initializer) {
                            return false;
                        }
                    }
                }
                ClassMemberKind::StaticBlock(block) if !self.block_pure(&block.body) => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    fn array_pattern_pure(
        &mut self,
        pattern: &ArrayBindingPattern,
        initializer: Option<&Expression>,
    ) -> bool {
        let Some(initializer) = initializer else {
            return true;
        };
        let ExpressionKind::ArrayLiteral(elements) = &initializer.kind else {
            return false;
        };
        if elements
            .iter()
            .any(|element| matches!(element, ArrayElement::Spread(_)))
        {
            return false;
        }
        if elements.iter().any(|element| match element {
            ArrayElement::Expression(expression) => !self.expr_pure(expression),
            ArrayElement::Hole => false,
            ArrayElement::Spread(_) => true,
        }) {
            return false;
        }
        pattern.elements.iter().all(|element| match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                let default_pure = default_value
                    .as_ref()
                    .map(|value| self.expr_pure(value))
                    .unwrap_or(true);
                default_pure && self.binding_pattern_pure(pattern)
            }
            ArrayBindingElement::Hole(_) => true,
            ArrayBindingElement::Rest(rest) => self.binding_pattern_pure(&rest.pattern),
        })
    }

    fn binding_pattern_pure(&mut self, pattern: &BindingPattern) -> bool {
        match pattern {
            BindingPattern::Identifier(_) => true,
            BindingPattern::Array(array) => array.elements.iter().all(|element| match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    default_value
                        .as_ref()
                        .map(|value| self.expr_pure(value))
                        .unwrap_or(true)
                        && self.binding_pattern_pure(pattern)
                }
                ArrayBindingElement::Hole(_) => true,
                ArrayBindingElement::Rest(rest) => self.binding_pattern_pure(&rest.pattern),
            }),
        }
    }

    fn block_pure(&mut self, block: &BlockStatement) -> bool {
        self.scopes.push(HashMap::new());
        for statement in &block.statements {
            if !self.stmt_pure(statement) {
                self.scopes.pop();
                return false;
            }
        }
        self.scopes.pop();
        true
    }

    fn stmt_pure(&mut self, statement: &Statement) -> bool {
        match &statement.kind {
            StatementKind::Function(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Import(_)
            | StatementKind::Empty
            | StatementKind::Break(_)
            | StatementKind::Continue(_) => true,
            StatementKind::Class(class) => self.class_definition_pure(class),
            StatementKind::Enum(enum_declaration) => {
                enum_declaration.members.iter().all(|member| {
                    member
                        .initializer
                        .as_ref()
                        .map(|initializer| self.expr_pure(initializer))
                        .unwrap_or(true)
                })
            }
            StatementKind::Namespace(namespace) => {
                self.scopes.push(HashMap::new());
                let pure = namespace
                    .body
                    .iter()
                    .all(|statement| self.stmt_pure(statement));
                self.scopes.pop();
                pure
            }
            StatementKind::Variable(variable) => self.variable_statement_pure(variable),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.stmt_pure(inner)
                }
                ExportKind::DefaultExpression(expression) => self.expr_pure(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => true,
            },
            StatementKind::Expression(expression) => self.expr_pure(&expression.expression),
            StatementKind::Return(return_statement) => return_statement
                .argument
                .as_ref()
                .map(|argument| self.expr_pure(argument))
                .unwrap_or(true),
            StatementKind::Block(block) => self.block_pure(block),
            StatementKind::If(if_statement) => {
                if !self.expr_pure(&if_statement.condition) {
                    return false;
                }
                if !self.stmt_pure(&if_statement.then_branch) {
                    return false;
                }
                if let Some(else_branch) = &if_statement.else_branch {
                    if !self.stmt_pure(else_branch) {
                        return false;
                    }
                }
                true
            }
            StatementKind::While(_)
            | StatementKind::DoWhile(_)
            | StatementKind::For(_)
            | StatementKind::ForIn(_)
            | StatementKind::ForOf(_)
            | StatementKind::Try(_)
            | StatementKind::Using(_) => false,
        }
    }

    fn variable_statement_pure(&mut self, variable: &VariableStatement) -> bool {
        let mut pure = true;
        let mut new_types = Vec::new();
        for declarator in &variable.declarations {
            let initializer_pure = match &declarator.pattern {
                BindingPattern::Identifier(_) => declarator
                    .initializer
                    .as_ref()
                    .map(|initializer| self.expr_pure(initializer))
                    .unwrap_or(true),
                BindingPattern::Array(array) => {
                    self.array_pattern_pure(array, declarator.initializer.as_ref())
                }
            };
            if !initializer_pure {
                pure = false;
            }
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
                    new_types.push((name, type_name.clone()));
                }
            }
        }
        if let Some(scope) = self.scopes.last_mut() {
            for (name, type_name) in new_types {
                scope.insert(name, type_name);
            }
        }
        pure
    }

    fn function_body_pure(&mut self, function: &FunctionDeclaration) -> bool {
        if has_compile_time_evaluation(&function.annotations) {
            return true;
        }
        self.scopes.push(HashMap::new());
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            for name in binding_pattern_names(&parameter.pattern) {
                if let Some(type_name) = &type_name {
                    self.scopes
                        .last_mut()
                        .expect("function scope")
                        .insert(name, type_name.clone());
                }
            }
            if let Some(default_value) = &parameter.default_value {
                if !self.expr_pure(default_value) {
                    self.scopes.pop();
                    return false;
                }
            }
        }
        let pure = self.block_pure(&function.body);
        self.scopes.pop();
        pure
    }
}

fn compute_function_purity(
    modules: &BTreeMap<PathBuf, ModuleInfo>,
) -> BTreeMap<(PathBuf, String), bool> {
    let mut purity: BTreeMap<(PathBuf, String), bool> = BTreeMap::new();
    for (path, info) in modules {
        for statement_index in info
            .file
            .statements
            .iter()
            .enumerate()
            .map(|(index, _)| index)
        {
            let statement = &info.file.statements[statement_index];
            let Some(function) = function_declaration(statement) else {
                continue;
            };
            if has_compile_time_evaluation(&function.annotations) && !function.name.name.is_empty()
            {
                purity.insert((path.clone(), function.name.name.clone()), true);
            }
        }
    }
    loop {
        let mut changed = false;
        for (path, info) in modules {
            for (name, statements) in &info.function_groups {
                let key = (path.clone(), name.clone());
                if purity.get(&key).copied().unwrap_or(false) {
                    continue;
                }
                let all_pure = statements.iter().all(|statement_index| {
                    let statement = &info.file.statements[*statement_index];
                    let Some(function) = function_declaration(statement) else {
                        return false;
                    };
                    if has_compile_time_evaluation(&function.annotations) {
                        return true;
                    }
                    let mut env = PurityEnv::new(info, &purity);
                    env.function_body_pure(function)
                });
                if all_pure && !statements.is_empty() {
                    purity.insert(key, true);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    purity
}

fn compute_side_effects(
    modules: &mut BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) {
    for info in modules.values_mut() {
        let mut env = PurityEnv::new(info, purity);
        let mut stmt_impure = Vec::with_capacity(info.file.statements.len());
        for statement in &info.file.statements {
            stmt_impure.push(!env.stmt_pure(statement));
        }
        info.direct_side_effects = stmt_impure.iter().any(|impure| *impure);
        info.stmt_impure = stmt_impure;
    }
    let mut side_effectful = modules
        .iter()
        .map(|(path, info)| (path.clone(), info.direct_side_effects))
        .collect::<BTreeMap<_, _>>();
    loop {
        let mut changed = false;
        for (path, info) in modules.iter() {
            if side_effectful.get(path).copied().unwrap_or(false) {
                continue;
            }
            let inherited = info.dependencies.iter().any(|(_, target)| {
                target
                    .as_ref()
                    .and_then(|target| side_effectful.get(target).copied())
                    .unwrap_or(false)
            });
            if inherited {
                side_effectful.insert(path.clone(), true);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (path, info) in modules.iter_mut() {
        info.side_effectful = side_effectful.get(path).copied().unwrap_or(false);
    }
}

fn resolve_type_members(
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    type_name: &str,
    visited: &mut BTreeSet<(PathBuf, String)>,
) -> Option<BTreeSet<String>> {
    let key = (module_info.path.clone(), type_name.to_owned());
    if !visited.insert(key) {
        return Some(BTreeSet::new());
    }
    if let Some(interface) = module_info.interfaces.get(type_name) {
        let mut members = interface.members.clone();
        for base in &interface.bases {
            members.extend(resolve_type_members(module_info, all_infos, base, visited)?);
        }
        return Some(members);
    }
    if let Some(class) = module_info.classes.get(type_name) {
        let mut members = class.members.clone();
        for base in &class.bases {
            members.extend(resolve_type_members(module_info, all_infos, base, visited)?);
        }
        return Some(members);
    }
    if let Some(binding) = module_info.imports.get(type_name) {
        if !binding.is_namespace {
            if let Some(target) = &binding.target {
                if let Some(target_info) = all_infos.get(target) {
                    return resolve_type_members(
                        target_info,
                        all_infos,
                        &binding.imported,
                        visited,
                    );
                }
            }
        }
    }
    None
}

fn class_override_info(
    module_info: &ModuleInfo,
    class_name: &str,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> Option<BTreeSet<String>> {
    let class = module_info.classes.get(class_name)?;
    if class.unknown_base {
        return None;
    }
    if class.bases.is_empty() {
        return Some(BTreeSet::new());
    }
    let mut names = BTreeSet::new();
    for base in &class.bases {
        let mut visited = BTreeSet::new();
        let members = resolve_type_members(module_info, all_infos, base, &mut visited)?;
        names.extend(members);
    }
    Some(names)
}

fn class_member_kept(
    module_info: &ModuleInfo,
    class_name: &str,
    member: &ClassMember,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    let member_name = class_member_name(&member.kind);
    match &member.kind {
        ClassMemberKind::Constructor(_) | ClassMemberKind::StaticBlock(_) => true,
        ClassMemberKind::Field(_) => true,
        ClassMemberKind::IndexSignature(_) => true,
        ClassMemberKind::Method(method) => {
            let name = member_name.unwrap_or_default();
            if method.modifiers.is_override
                || method.modifiers.is_abstract
                || is_protocol_method(&name)
                || state.member_names.contains(&name)
            {
                return true;
            }
            match class_override_info(module_info, class_name, all_infos) {
                None => true,
                Some(overrides) => overrides.contains(&name),
            }
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            let name = member_name.unwrap_or_default();
            if accessor.modifiers.is_override
                || accessor.modifiers.is_abstract
                || is_protocol_method(&name)
                || state.member_names.contains(&name)
            {
                return true;
            }
            match class_override_info(module_info, class_name, all_infos) {
                None => true,
                Some(overrides) => overrides.contains(&name),
            }
        }
    }
}

fn export_requests_local_name(module_info: &ModuleInfo, name: &str, state: &ShakeState) -> bool {
    if state.all_exports.contains(&module_info.path) {
        return module_info
            .exports
            .values()
            .any(|definition| matches!(definition, ExportDef::Local(local) if local == name));
    }
    state.requested_exports.iter().any(|(path, export_name)| {
        *path == module_info.path
            && matches!(
                module_info.exports.get(export_name),
                Some(ExportDef::Local(local)) if local == name
            )
    })
}

fn is_subtype(
    argument: &str,
    parameter: &str,
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    if argument == parameter {
        return true;
    }
    if matches!(parameter, "Object" | "unknown") {
        return true;
    }
    if matches!(argument, "null" | "undefined") {
        return true;
    }
    let mut queue = vec![argument.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(current) = queue.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        let bases = if let Some(class) = module_info.classes.get(&current) {
            class.bases.clone()
        } else if let Some(binding) = module_info.imports.get(&current) {
            if let Some(target) = &binding.target {
                all_infos
                    .get(target)
                    .and_then(|info| info.classes.get(&binding.imported))
                    .map(|class| class.bases.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        for base in bases {
            if base == parameter {
                return true;
            }
            queue.push(base);
        }
    }
    false
}

fn overload_accepts(
    function: &FunctionDeclaration,
    site: &CallSite,
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    if site.has_spread {
        return true;
    }
    let has_rest = function
        .parameters
        .iter()
        .any(|parameter| parameter.is_rest);
    let required = function
        .parameters
        .iter()
        .filter(|parameter| {
            !parameter.is_rest && !parameter.optional && parameter.default_value.is_none()
        })
        .count();
    if site.arg_count < required {
        return false;
    }
    if !has_rest && site.arg_count > function.parameters.len() {
        return false;
    }
    for (index, argument) in site.args.iter().enumerate() {
        let parameter = if index < function.parameters.len() {
            &function.parameters[index]
        } else if let Some(rest) = function
            .parameters
            .last()
            .filter(|parameter| parameter.is_rest)
        {
            rest
        } else {
            return false;
        };
        let ArgInfo::Known(argument_type) = argument else {
            continue;
        };
        let parameter_type = parameter
            .type_node
            .as_ref()
            .and_then(type_node_name)
            .or_else(|| {
                parameter
                    .default_value
                    .as_ref()
                    .and_then(expression_literal_type)
            });
        let Some(parameter_type) = parameter_type else {
            continue;
        };
        if !is_subtype(argument_type, &parameter_type, module_info, all_infos) {
            return false;
        }
    }
    true
}

fn selected_function_overloads(
    module_info: &ModuleInfo,
    name: &str,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> BTreeSet<usize> {
    let Some(group) = module_info.function_groups.get(name) else {
        return BTreeSet::new();
    };
    let all = || group.iter().copied().collect::<BTreeSet<_>>();
    if !state
        .referenced_names
        .contains(&(module_info.path.clone(), name.to_owned()))
        && !group.iter().any(|index| {
            state
                .active_extra
                .contains(&(module_info.path.clone(), *index))
        })
    {
        return BTreeSet::new();
    }
    if state
        .value_refs
        .contains(&(module_info.path.clone(), name.to_owned()))
        || export_requests_local_name(module_info, name, state)
    {
        return all();
    }
    let Some(sites) = state
        .call_sites
        .get(&(module_info.path.clone(), name.to_owned()))
    else {
        return all();
    };
    if sites.is_empty() || sites.iter().any(|site| site.has_spread) {
        return all();
    }
    let mut selected = BTreeSet::new();
    for statement_index in group {
        let statement = &module_info.file.statements[*statement_index];
        let Some(function) = function_declaration(statement) else {
            selected.insert(*statement_index);
            continue;
        };
        if sites
            .iter()
            .any(|site| overload_accepts(function, site, module_info, all_infos))
        {
            selected.insert(*statement_index);
        }
    }
    if selected.is_empty() {
        return all();
    }
    selected
}

struct Scanner<'a> {
    module: &'a Path,
    info: &'a ModuleInfo,
    all_infos: &'a BTreeMap<PathBuf, ModuleInfo>,
    state: &'a mut ShakeState,
    scopes: Vec<HashMap<String, Option<String>>>,
}

impl<'a> Scanner<'a> {
    fn new(
        info: &'a ModuleInfo,
        all_infos: &'a BTreeMap<PathBuf, ModuleInfo>,
        state: &'a mut ShakeState,
    ) -> Self {
        Self {
            module: &info.path,
            info,
            all_infos,
            state,
            scopes: Vec::new(),
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope| scope.contains_key(name))
    }

    fn lookup_type(&self, name: &str) -> Option<String> {
        for scope in self.scopes.iter().rev() {
            if let Some(found) = scope.get(name) {
                return found.clone();
            }
        }
        self.info.top_var_types.get(name).cloned()
    }

    fn record_ref(&mut self, name: &str) {
        if !self.is_local(name) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .plain_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
        }
    }

    fn record_value_ref(&mut self, name: &str) {
        if !self.is_local(name) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .plain_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .value_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
        }
    }

    fn record_member_access(&mut self, receiver: &str, property: &str) {
        self.state.member_names.insert(property.to_owned());
        if !self.is_local(receiver) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), receiver.to_owned()));
            self.state
                .value_refs
                .insert((self.module.to_path_buf(), receiver.to_owned()));
            self.state.member_receivers.insert((
                self.module.to_path_buf(),
                receiver.to_owned(),
                property.to_owned(),
            ));
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn insert_local(&mut self, name: String, type_name: Option<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, type_name);
        }
    }

    fn precollect_block_bindings(&mut self, statements: &[Statement]) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Function(function) => {
                    if !function.name.name.is_empty() {
                        self.insert_local(function.name.name.clone(), None);
                    }
                }
                StatementKind::Class(class) => {
                    if !class.name.name.is_empty() {
                        self.insert_local(class.name.name.clone(), None);
                    }
                }
                StatementKind::Enum(enum_declaration) => {
                    if !enum_declaration.name.name.is_empty() {
                        self.insert_local(enum_declaration.name.name.clone(), None);
                    }
                }
                StatementKind::Interface(interface) => {
                    if !interface.name.name.is_empty() {
                        self.insert_local(interface.name.name.clone(), None);
                    }
                }
                StatementKind::TypeAlias(alias) => {
                    if !alias.name.name.is_empty() {
                        self.insert_local(alias.name.name.clone(), None);
                    }
                }
                StatementKind::Namespace(namespace) => {
                    if let Some(name) = entity_name_first(&namespace.name) {
                        self.insert_local(name, None);
                    }
                }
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
                            self.insert_local(name, type_name.clone());
                        }
                    }
                }
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                        self.precollect_block_bindings(std::slice::from_ref(inner.as_ref()))
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn scan_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Function(function) => self.scan_function_declaration(function),
            StatementKind::Class(class) => self.scan_class_declaration(class),
            StatementKind::Enum(enum_declaration) => {
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.scan_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => self.scan_interface(interface),
            StatementKind::TypeAlias(alias) => {
                self.push_scope();
                for parameter in &alias.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                match &alias.body {
                    TypeAliasBody::Alias(node) => self.scan_type_node(node),
                    TypeAliasBody::Computation(block) => self.scan_type_computation(block),
                }
                self.pop_scope();
            }
            StatementKind::Namespace(namespace) => self.scan_namespace(namespace),
            StatementKind::Annotation(_) | StatementKind::Macro(_) => {}
            StatementKind::DeclareGlobal(declare_global) => {
                self.scan_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => self.scan_variable_statement(variable),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.scan_statement(inner)
                }
                ExportKind::DefaultExpression(expression) => self.scan_expression(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.scan_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.scan_expression(&if_statement.condition);
                self.push_scope();
                self.scan_statement(&if_statement.then_branch);
                self.pop_scope();
                if let Some(else_branch) = &if_statement.else_branch {
                    self.push_scope();
                    self.scan_statement(else_branch);
                    self.pop_scope();
                }
            }
            StatementKind::While(while_statement) => {
                self.scan_expression(&while_statement.condition);
                self.push_scope();
                self.scan_statement(&while_statement.body);
                self.pop_scope();
            }
            StatementKind::DoWhile(do_while) => {
                self.scan_expression(&do_while.condition);
                self.push_scope();
                self.scan_statement(&do_while.body);
                self.pop_scope();
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.scan_variable_statement(variable);
                        }
                        ForInitializer::Expression(expression) => {
                            self.scan_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.scan_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.scan_expression(update);
                }
                self.scan_statement(&for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in) => {
                self.push_scope();
                match &for_in.binding {
                    ForEachBinding::Variable(variable) => self.scan_variable_statement(variable),
                    ForEachBinding::Expression(expression) => self.scan_expression(expression),
                }
                self.scan_expression(&for_in.expression);
                self.scan_statement(&for_in.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of) => {
                self.push_scope();
                match &for_of.binding {
                    ForEachBinding::Variable(variable) => self.scan_variable_statement(variable),
                    ForEachBinding::Expression(expression) => self.scan_expression(expression),
                }
                self.scan_expression(&for_of.expression);
                self.scan_statement(&for_of.body);
                self.pop_scope();
            }
            StatementKind::Try(try_statement) => {
                self.push_scope();
                self.scan_block(&try_statement.body);
                self.pop_scope();
                for clause in &try_statement.catch_clauses {
                    self.push_scope();
                    if let Some(parameter) = &clause.parameter {
                        let type_name = parameter.type_node.as_ref().and_then(type_node_name);
                        self.insert_local(parameter.name.name.clone(), type_name);
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(pattern) = &parameter.pattern {
                            self.scan_pattern(pattern);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.scan_expression(guard);
                        }
                    }
                    self.scan_block(&clause.body);
                    self.pop_scope();
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.push_scope();
                    self.scan_block(finally_body);
                    self.pop_scope();
                }
            }
            StatementKind::Using(using) => {
                for declarator in &using.declarations {
                    if let Some(type_node) = &declarator.type_node {
                        self.scan_type_node(type_node);
                    }
                    self.scan_expression(&declarator.initializer);
                    self.insert_local(declarator.name.name.clone(), None);
                }
            }
            StatementKind::Block(block) => {
                self.push_scope();
                self.scan_block(block);
                self.pop_scope();
            }
            StatementKind::Expression(expression) => {
                self.scan_expression(&expression.expression);
            }
            StatementKind::Import(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Empty => {}
        }
    }

    fn scan_block(&mut self, block: &BlockStatement) {
        self.precollect_block_bindings(&block.statements);
        for statement in &block.statements {
            self.scan_statement(statement);
        }
    }

    fn scan_variable_statement(&mut self, variable: &VariableStatement) {
        for declarator in &variable.declarations {
            if let Some(type_node) = &declarator.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(initializer) = &declarator.initializer {
                self.scan_expression(initializer);
            }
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
                self.insert_local(name, type_name.clone());
            }
        }
    }

    fn scan_function_declaration(&mut self, function: &FunctionDeclaration) {
        self.push_scope();
        for parameter in &function.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &function.return_type {
            self.scan_type_node(return_type);
        }
        self.scan_block(&function.body);
        self.pop_scope();
    }

    fn scan_class_declaration(&mut self, class: &ClassDeclaration) {
        self.push_scope();
        for parameter in &class.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        if let Some(heritage) = &class.extends {
            match heritage {
                ClassHeritage::Type(node) => self.scan_type_node(node),
                ClassHeritage::Expression(expression) => self.scan_expression(expression),
            }
        }
        for interface in &class.implements {
            self.scan_type_node(interface);
        }
        for member in &class.members {
            if !class_member_kept(
                self.info,
                &class.name.name,
                member,
                self.state,
                self.all_infos,
            ) {
                continue;
            }
            self.scan_class_member(member);
        }
        self.pop_scope();
    }

    fn scan_class_expression(&mut self, class: &ClassExpression) {
        self.push_scope();
        for parameter in &class.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        if let Some(heritage) = &class.extends {
            match heritage {
                ClassHeritage::Type(node) => self.scan_type_node(node),
                ClassHeritage::Expression(expression) => self.scan_expression(expression),
            }
        }
        for interface in &class.implements {
            self.scan_type_node(interface);
        }
        for member in &class.members {
            self.scan_class_member(member);
        }
        self.pop_scope();
    }

    fn scan_class_member(&mut self, member: &ClassMember) {
        if let Some(computed) = member.kind.computed_name() {
            self.scan_expression(computed);
        }
        match &member.kind {
            ClassMemberKind::Field(field) => {
                if let Some(type_node) = &field.type_node {
                    self.scan_type_node(type_node);
                }
                if let Some(initializer) = &field.initializer {
                    self.scan_expression(initializer);
                }
            }
            ClassMemberKind::Method(method) => {
                self.push_scope();
                for parameter in &method.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                for parameter in &method.parameters {
                    let type_name = parameter
                        .type_node
                        .as_ref()
                        .and_then(type_node_name)
                        .or_else(|| {
                            parameter
                                .default_value
                                .as_ref()
                                .and_then(expression_literal_type)
                        });
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                if let Some(return_type) = &method.return_type {
                    self.scan_type_node(return_type);
                }
                self.scan_block(&method.body);
                self.pop_scope();
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.push_scope();
                for parameter in &accessor.parameters {
                    let type_name = parameter.type_node.as_ref().and_then(type_node_name);
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                if let Some(return_type) = &accessor.return_type {
                    self.scan_type_node(return_type);
                }
                if let Some(body) = &accessor.body {
                    self.scan_block(body);
                }
                self.pop_scope();
            }
            ClassMemberKind::Constructor(constructor) => {
                self.push_scope();
                for parameter in &constructor.parameters {
                    let type_name = parameter
                        .type_node
                        .as_ref()
                        .and_then(type_node_name)
                        .or_else(|| {
                            parameter
                                .default_value
                                .as_ref()
                                .and_then(expression_literal_type)
                        });
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                self.scan_block(&constructor.body);
                self.pop_scope();
            }
            ClassMemberKind::StaticBlock(block) => {
                self.push_scope();
                self.scan_block(&block.body);
                self.pop_scope();
            }
            ClassMemberKind::IndexSignature(index) => {
                self.scan_type_node(&index.parameter_type);
                self.scan_type_node(&index.type_node);
            }
        }
    }

    fn scan_interface(&mut self, interface: &InterfaceDeclaration) {
        self.push_scope();
        for parameter in &interface.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for base in &interface.extends {
            self.scan_type_node(base);
        }
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => self.scan_type_node(&field.type_node),
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.push_scope();
                    for parameter in &method.type_parameters {
                        self.insert_local(parameter.name.name.clone(), None);
                        if let Some(constraint) = &parameter.constraint {
                            self.scan_type_node(constraint);
                        }
                        if let Some(default) = &parameter.default {
                            self.scan_type_node(default);
                        }
                    }
                    for parameter in &method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(default_value) = &parameter.default_value {
                            self.scan_expression(default_value);
                        }
                        for name in binding_pattern_names(&parameter.pattern) {
                            self.insert_local(name, None);
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        self.scan_type_node(return_type);
                    }
                    if let Some(body) = &method.body {
                        self.scan_block(body);
                    }
                    self.pop_scope();
                }
                InterfaceMemberKind::IndexSignature(index) => {
                    self.scan_type_node(&index.parameter_type);
                    self.scan_type_node(&index.type_node);
                }
                InterfaceMemberKind::CallSignature(call)
                | InterfaceMemberKind::ConstructSignature(call) => {
                    self.push_scope();
                    for parameter in &call.type_parameters {
                        self.insert_local(parameter.name.name.clone(), None);
                        if let Some(constraint) = &parameter.constraint {
                            self.scan_type_node(constraint);
                        }
                        if let Some(default) = &parameter.default {
                            self.scan_type_node(default);
                        }
                    }
                    for parameter in &call.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(default_value) = &parameter.default_value {
                            self.scan_expression(default_value);
                        }
                    }
                    self.scan_type_node(&call.return_type);
                    self.pop_scope();
                }
            }
        }
        self.pop_scope();
    }

    fn scan_namespace(&mut self, namespace: &NamespaceDeclaration) {
        let name = entity_name_first(&namespace.name).unwrap_or_default();
        let opaque = self
            .state
            .namespace_opaque
            .contains(&(self.module.to_path_buf(), name.clone()))
            || self
                .state
                .plain_refs
                .contains(&(self.module.to_path_buf(), name.clone()));
        let exported_requested = export_requests_local_name(self.info, &name, self.state);
        for statement in &namespace.body {
            let keep_all = opaque || exported_requested;
            if !keep_all && !self.namespace_member_kept(statement) {
                continue;
            }
            self.scan_statement(statement);
        }
    }

    fn namespace_member_kept(&self, statement: &Statement) -> bool {
        let names = declaration_names_in_statement(statement);
        if names.is_empty() {
            return true;
        }
        names
            .iter()
            .any(|name| self.state.member_names.contains(name))
    }

    fn scan_declare_global(&mut self, declare_global: &DeclareGlobalDeclaration) {
        for statement in &declare_global.body {
            let StatementKind::Interface(interface) = &statement.kind else {
                continue;
            };
            for member in &interface.members {
                let name = interface_member_name(&member.kind).unwrap_or_default();
                match &member.kind {
                    InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) => {
                        if method.body.is_none() {
                            continue;
                        }
                        if !self.state.member_names.contains(&name) && !is_protocol_method(&name) {
                            continue;
                        }
                        self.push_scope();
                        for parameter in &method.parameters {
                            if let Some(type_node) = &parameter.type_node {
                                self.scan_type_node(type_node);
                            }
                            if let Some(default_value) = &parameter.default_value {
                                self.scan_expression(default_value);
                            }
                            for binding in binding_pattern_names(&parameter.pattern) {
                                self.insert_local(binding, None);
                            }
                        }
                        if let Some(return_type) = &method.return_type {
                            self.scan_type_node(return_type);
                        }
                        if let Some(body) = &method.body {
                            self.scan_block(body);
                        }
                        self.pop_scope();
                    }
                    _ => {}
                }
            }
        }
    }

    fn scan_type_computation(&mut self, block: &TypeComputationBlock) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(alias) => {
                    self.push_scope();
                    self.insert_local(alias.name.name.clone(), None);
                    match &alias.body {
                        TypeAliasBody::Alias(node) => self.scan_type_node(node),
                        TypeAliasBody::Computation(inner) => self.scan_type_computation(inner),
                    }
                    self.pop_scope();
                }
                TypeComputationStatement::Return(return_type) => {
                    self.scan_type_node(&return_type.type_node)
                }
                TypeComputationStatement::If(if_statement) => {
                    self.scan_type_node(&if_statement.condition);
                    self.scan_type_computation(&if_statement.then_branch);
                    if let Some(else_branch) = &if_statement.else_branch {
                        self.scan_type_computation_statement(else_branch);
                    }
                }
                TypeComputationStatement::Block(inner) => self.scan_type_computation(inner),
            }
        }
    }

    fn scan_type_computation_statement(&mut self, statement: &TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                self.push_scope();
                self.insert_local(alias.name.name.clone(), None);
                match &alias.body {
                    TypeAliasBody::Alias(node) => self.scan_type_node(node),
                    TypeAliasBody::Computation(inner) => self.scan_type_computation(inner),
                }
                self.pop_scope();
            }
            TypeComputationStatement::Return(return_type) => {
                self.scan_type_node(&return_type.type_node)
            }
            TypeComputationStatement::If(if_statement) => {
                self.scan_type_node(&if_statement.condition);
                self.scan_type_computation(&if_statement.then_branch);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.scan_type_computation_statement(else_branch);
                }
            }
            TypeComputationStatement::Block(inner) => self.scan_type_computation(inner),
        }
    }

    fn scan_type_node(&mut self, node: &TypeNode) {
        match &node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.record_ref(&name.name);
                for argument in arguments {
                    self.scan_type_node(argument);
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(first) = name.segments.first() {
                    self.record_ref(&first.name);
                }
                for argument in arguments {
                    self.scan_type_node(argument);
                }
            }
            TypeNodeKind::Infer { name, constraint } => {
                self.insert_local(name.name.clone(), None);
                if let Some(constraint) = constraint {
                    self.scan_type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::EntityName(name) => {
                    if let Some(first) = name.segments.first() {
                        self.record_value_ref(&first.name);
                    }
                }
                TypeQueryOperand::Import(_) => {}
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.scan_type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.scan_type_node(object_type);
                self.scan_type_node(index_type);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.scan_type_node(element);
                }
            }
            TypeNodeKind::Union(types) | TypeNodeKind::Intersection(types) => {
                for ty in types {
                    self.scan_type_node(ty);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.scan_type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.push_scope();
                for parameter in &function.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                for parameter in &function.parameters {
                    self.scan_type_node(&parameter.type_node);
                    if let Some(name) = &parameter.name {
                        self.insert_local(name.name.clone(), None);
                    }
                }
                self.scan_type_node(&function.type_node);
                self.pop_scope();
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.scan_type_node(check_type);
                self.scan_type_node(extends_type);
                self.scan_type_node(true_type);
                self.scan_type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.scan_type_node(left);
                self.scan_type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.scan_type_node(&property.type_node)
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            for parameter in &method.type_parameters {
                                self.insert_local(parameter.name.name.clone(), None);
                                if let Some(constraint) = &parameter.constraint {
                                    self.scan_type_node(constraint);
                                }
                                if let Some(default) = &parameter.default {
                                    self.scan_type_node(default);
                                }
                            }
                            for parameter in &method.parameters {
                                self.scan_type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.scan_type_node(return_type);
                            }
                            self.pop_scope();
                        }
                        TypeMemberKind::IndexSignature(index) => {
                            self.scan_type_node(&index.parameter_type);
                            self.scan_type_node(&index.type_node);
                        }
                        TypeMemberKind::CallSignature(function)
                        | TypeMemberKind::ConstructSignature(function) => {
                            self.push_scope();
                            for parameter in &function.parameters {
                                self.scan_type_node(&parameter.type_node);
                            }
                            self.scan_type_node(&function.type_node);
                            self.pop_scope();
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.push_scope();
                self.insert_local(mapped.type_parameter.name.clone(), None);
                self.scan_type_node(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.scan_type_node(name_type);
                }
                self.scan_type_node(&mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for ty in &template.types {
                    self.scan_type_node(ty);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.scan_type_node(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.scan_type_node(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.scan_type_node(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(ty) => self.scan_type_node(ty),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.scan_type_node(type_node)
                                    }
                                }
                            }
                        }
                    }
                    self.pop_scope();
                }
            }
        }
    }

    fn scan_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole | PatternKind::Literal(_) => {}
            PatternKind::Binding(identifier) => {
                self.insert_local(identifier.name.clone(), None);
            }
            PatternKind::FloatConstant(_) => {}
            PatternKind::Type { binding, type_node } => {
                if let Some(binding) = binding {
                    self.insert_local(binding.name.clone(), None);
                }
                self.scan_type_node(type_node);
            }
            PatternKind::Or(patterns) => {
                for inner in patterns {
                    self.scan_pattern(inner);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.scan_pattern(element);
                }
            }
            PatternKind::Enum { name, payload, .. } => {
                if let Some(first) = name.segments.first() {
                    self.record_ref(&first.name);
                }
                if let Some(payload) = payload {
                    for inner in payload {
                        self.scan_pattern(inner);
                    }
                }
            }
            PatternKind::Rest(inner) => self.scan_pattern(inner),
        }
    }

    fn infer_arg_type(&self, expression: &Expression) -> ArgInfo {
        match &expression.kind {
            ExpressionKind::IntLiteral(_) => ArgInfo::Known("Int".to_owned()),
            ExpressionKind::FloatLiteral(_) => ArgInfo::Known("Float".to_owned()),
            ExpressionKind::StringLiteral(_) => ArgInfo::Known("String".to_owned()),
            ExpressionKind::BooleanLiteral(_) => ArgInfo::Known("Boolean".to_owned()),
            ExpressionKind::NullLiteral => ArgInfo::Known("null".to_owned()),
            ExpressionKind::UndefinedLiteral => ArgInfo::Known("undefined".to_owned()),
            ExpressionKind::ArrayLiteral(_) => ArgInfo::Known("Array".to_owned()),
            ExpressionKind::New { callee, .. } => match &callee.kind {
                ExpressionKind::Identifier(identifier) => ArgInfo::Known(identifier.name.clone()),
                _ => ArgInfo::Unknown,
            },
            ExpressionKind::As { type_node, .. } => type_node_name(type_node)
                .map(ArgInfo::Known)
                .unwrap_or(ArgInfo::Unknown),
            ExpressionKind::Identifier(identifier) => self
                .lookup_type(&identifier.name)
                .map(ArgInfo::Known)
                .unwrap_or(ArgInfo::Unknown),
            ExpressionKind::Parenthesized(inner) => self.infer_arg_type(inner),
            _ => ArgInfo::Unknown,
        }
    }

    fn scan_call_arguments(&mut self, arguments: &[CallArgument]) -> CallSite {
        let mut args = Vec::with_capacity(arguments.len());
        let mut has_spread = false;
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.scan_expression(expression);
                    args.push(self.infer_arg_type(expression));
                }
                CallArgument::Spread(spread) => {
                    has_spread = true;
                    self.scan_expression(&spread.argument);
                    args.push(ArgInfo::Unknown);
                }
            }
        }
        CallSite {
            arg_count: arguments.len(),
            args,
            has_spread,
        }
    }

    fn scan_member(&mut self, object: &Expression, property: &Identifier) {
        self.state.member_names.insert(property.name.clone());
        match &object.kind {
            ExpressionKind::Identifier(identifier) => {
                if !self.is_local(&identifier.name) {
                    self.record_member_access(&identifier.name, &property.name);
                }
            }
            ExpressionKind::Parenthesized(inner) => match &inner.kind {
                ExpressionKind::Identifier(identifier) => {
                    if !self.is_local(&identifier.name) {
                        self.record_member_access(&identifier.name, &property.name);
                    }
                }
                _ => self.scan_expression(object),
            },
            ExpressionKind::This | ExpressionKind::Super => {}
            _ => self.scan_expression(object),
        }
    }

    fn scan_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::Identifier(identifier) => self.record_value_ref(&identifier.name),
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.scan_expression(expression),
                        ArrayElement::Spread(spread) => self.scan_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.scan_expression(inner),
            ExpressionKind::Unary { operand, .. } => self.scan_expression(operand),
            ExpressionKind::Update { operand, .. } => self.scan_expression(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.scan_expression(left);
                self.scan_expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.scan_expression(value);
                self.scan_type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.scan_expression(condition);
                self.scan_expression(when_true);
                self.scan_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.scan_expression(target);
                self.scan_expression(value);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            } => {
                let site = self.scan_call_arguments(arguments);
                for argument in type_arguments {
                    self.scan_type_node(argument);
                }
                match &callee.kind {
                    ExpressionKind::Identifier(identifier) => {
                        if !self.is_local(&identifier.name) {
                            self.record_ref(&identifier.name);
                            let sites = self
                                .state
                                .call_sites
                                .entry((self.module.to_path_buf(), identifier.name.clone()))
                                .or_default();
                            if !sites.contains(&site) {
                                sites.push(site);
                            }
                        }
                    }
                    ExpressionKind::Member {
                        object, property, ..
                    } => {
                        self.scan_member(object, property);
                    }
                    _ => self.scan_expression(callee),
                }
                if let Some(closure) = trailing_closure {
                    self.scan_arrow(closure);
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => self.scan_member(object, property),
            ExpressionKind::Index { object, index, .. } => {
                self.scan_expression(object);
                self.scan_expression(index);
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.scan_call_arguments(arguments);
                for argument in type_arguments {
                    self.scan_type_node(argument);
                }
                match &callee.kind {
                    ExpressionKind::Identifier(identifier) => {
                        self.record_value_ref(&identifier.name);
                    }
                    ExpressionKind::Member {
                        object, property, ..
                    } => self.scan_member(object, property),
                    _ => self.scan_expression(callee),
                }
                if let Some(closure) = trailing_closure {
                    self.scan_arrow(closure);
                }
            }
            ExpressionKind::Await(inner) => self.scan_expression(inner),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.scan_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.scan_arrow(arrow),
            ExpressionKind::Function(function) => self.scan_function_expression(function),
            ExpressionKind::Class(class) => self.scan_class_expression(class),
            ExpressionKind::Import(import_expression) => {
                self.scan_expression(&import_expression.argument);
                match &import_expression.argument.kind {
                    ExpressionKind::StringLiteral(string) => {
                        self.state
                            .dynamic_imports
                            .insert((self.module.to_path_buf(), string.value.clone()));
                    }
                    ExpressionKind::Template(template) if template.expressions.is_empty() => {
                        let specifier = template
                            .quasis
                            .iter()
                            .map(|quasi| quasi.raw.as_str())
                            .collect::<String>();
                        self.state
                            .dynamic_imports
                            .insert((self.module.to_path_buf(), specifier));
                    }
                    _ => {
                        self.state
                            .dynamic_import_unknown
                            .insert(self.module.to_path_buf());
                    }
                }
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.scan_expression(inner);
                self.scan_type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.scan_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.scan_pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.scan_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.scan_expression(expression),
                        MatchArmBody::Block(block) => {
                            self.scan_block(block);
                        }
                    }
                    self.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.scan_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.scan_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    if let AnnotationArgument::Expression(expression) = argument {
                        self.scan_expression(expression);
                    }
                }
            }
        }
    }

    fn scan_arrow(&mut self, arrow: &ArrowFunctionExpression) {
        self.push_scope();
        for parameter in &arrow.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &arrow.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &arrow.return_type {
            self.scan_type_node(return_type);
        }
        match &arrow.body {
            ArrowFunctionBody::Block(block) => self.scan_block(block),
            ArrowFunctionBody::Expression(expression) => self.scan_expression(expression),
        }
        self.pop_scope();
    }

    fn scan_function_expression(&mut self, function: &FunctionExpression) {
        self.push_scope();
        for parameter in &function.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &function.return_type {
            self.scan_type_node(return_type);
        }
        self.scan_block(&function.body);
        self.pop_scope();
    }
}

fn declare_global_has_kept_method(info: &ModuleInfo, state: &ShakeState) -> bool {
    for statement in &info.file.statements {
        let StatementKind::DeclareGlobal(declare_global) = &statement.kind else {
            continue;
        };
        for inner in &declare_global.body {
            let StatementKind::Interface(interface) = &inner.kind else {
                continue;
            };
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if method.body.is_none() {
                        continue;
                    }
                    let name = interface_member_name(&member.kind).unwrap_or_default();
                    if state.member_names.contains(&name) || is_protocol_method(&name) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn variable_statement_active(
    info: &ModuleInfo,
    index: usize,
    variable: &VariableStatement,
    state: &ShakeState,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    if state.active_extra.contains(&(info.path.clone(), index)) {
        return true;
    }
    for declarator in &variable.declarations {
        if variable_declarator_impure(info, purity, declarator) {
            return true;
        }
        if binding_pattern_names(&declarator.pattern)
            .iter()
            .any(|name| {
                state
                    .referenced_names
                    .contains(&(info.path.clone(), name.clone()))
            })
        {
            return true;
        }
    }
    false
}

fn variable_declarator_impure(
    info: &ModuleInfo,
    purity: &BTreeMap<(PathBuf, String), bool>,
    declarator: &VariableDeclarator,
) -> bool {
    let mut env = PurityEnv::new(info, purity);
    match &declarator.pattern {
        BindingPattern::Identifier(_) => declarator
            .initializer
            .as_ref()
            .map(|initializer| !env.expr_pure(initializer))
            .unwrap_or(false),
        BindingPattern::Array(array) => {
            !env.array_pattern_pure(array, declarator.initializer.as_ref())
        }
    }
}

fn declaration_active(
    info: &ModuleInfo,
    index: usize,
    statement: &Statement,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    let path = &info.path;
    let impure = info.stmt_impure.get(index).copied().unwrap_or(false);
    if impure {
        return true;
    }
    if state.active_extra.contains(&(path.clone(), index)) {
        return true;
    }
    match &statement.kind {
        StatementKind::Function(function) => {
            if function.name.name.is_empty() {
                return false;
            }
            selected_function_overloads(info, &function.name.name, state, all_infos)
                .contains(&index)
        }
        StatementKind::Class(class) => {
            class.name.name.is_empty()
                || state
                    .referenced_names
                    .contains(&(path.clone(), class.name.name.clone()))
        }
        StatementKind::Enum(enum_declaration) => state
            .referenced_names
            .contains(&(path.clone(), enum_declaration.name.name.clone())),
        StatementKind::Interface(interface) => state
            .referenced_names
            .contains(&(path.clone(), interface.name.name.clone())),
        StatementKind::TypeAlias(alias) => state
            .referenced_names
            .contains(&(path.clone(), alias.name.name.clone())),
        StatementKind::Annotation(annotation) => state
            .referenced_names
            .contains(&(path.clone(), annotation.name.name.clone())),
        StatementKind::Macro(macro_declaration) => state
            .referenced_names
            .contains(&(path.clone(), macro_declaration.name.name.clone())),
        StatementKind::Namespace(namespace) => entity_name_first(&namespace.name)
            .map(|name| state.referenced_names.contains(&(path.clone(), name)))
            .unwrap_or(false),
        StatementKind::DeclareGlobal(_) => declare_global_has_kept_method(info, state),
        StatementKind::Variable(variable) => {
            variable_statement_active(info, index, variable, state, purity)
        }
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) => {
                declaration_active(info, index, inner, state, all_infos, purity)
            }
            ExportKind::DefaultDeclaration(inner) => {
                state.all_exports.contains(path)
                    || state
                        .requested_exports
                        .contains(&(path.clone(), "default".to_owned()))
                    || declaration_active(info, index, inner, state, all_infos, purity)
            }
            ExportKind::DefaultExpression(expression) => {
                !PurityEnv::new(info, purity).expr_pure(expression)
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => false,
        },
        StatementKind::Block(_)
        | StatementKind::Expression(_)
        | StatementKind::If(_)
        | StatementKind::While(_)
        | StatementKind::DoWhile(_)
        | StatementKind::For(_)
        | StatementKind::ForIn(_)
        | StatementKind::ForOf(_)
        | StatementKind::Try(_)
        | StatementKind::Using(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_) => false,
        StatementKind::Import(_) | StatementKind::Empty => false,
    }
}

fn top_statement_active(
    info: &ModuleInfo,
    index: usize,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    let statement = &info.file.statements[index];
    if matches!(
        statement.kind,
        StatementKind::Import(_) | StatementKind::Empty
    ) {
        return false;
    }
    if let StatementKind::Export(export) = &statement.kind {
        match &export.kind {
            ExportKind::Named { .. } | ExportKind::All { .. } => return false,
            ExportKind::DefaultExpression(expression) => {
                return info.stmt_impure[index]
                    || state.active_extra.contains(&(info.path.clone(), index))
                    || state.all_exports.contains(&info.path)
                    || state
                        .requested_exports
                        .contains(&(info.path.clone(), "default".to_owned()))
                    || !PurityEnv::new(info, purity).expr_pure(expression);
            }
            ExportKind::Declaration(inner) => {
                return declaration_active(info, index, inner, state, all_infos, purity)
                    || state.all_exports.contains(&info.path);
            }
            ExportKind::DefaultDeclaration(inner) => {
                return declaration_active(info, index, inner, state, all_infos, purity)
                    || state.all_exports.contains(&info.path)
                    || state
                        .requested_exports
                        .contains(&(info.path.clone(), "default".to_owned()));
            }
        }
    }
    declaration_active(info, index, statement, state, all_infos, purity)
}

fn shake_project(
    entry: &Path,
    modules: &BTreeMap<PathBuf, SourceFile>,
    roots: TreeShakeRoots,
) -> BTreeMap<PathBuf, SourceFile> {
    let resolver = Resolver::new(modules);
    let Some(entry_key) = resolver.resolve_entry(entry) else {
        return BTreeMap::new();
    };
    let mut infos = BTreeMap::new();
    for (path, file) in modules {
        infos.insert(
            path.clone(),
            collect_top_level_info(path.clone(), file.clone(), &resolver),
        );
    }
    let purity = compute_function_purity(&infos);
    compute_side_effects(&mut infos, &purity);

    let mut state = ShakeState::default();
    state.active_modules.insert(entry_key.clone());
    if roots == TreeShakeRoots::EntryExportsAndSideEffects {
        state.all_exports.insert(entry_key.clone());
    }

    loop {
        let before = state.clone();

        // Resolve requested exports and all-export requests.
        for (module, export_name) in state.requested_exports.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            if let Some(definition) = info.exports.get(&export_name).cloned() {
                match definition {
                    ExportDef::Local(local) => {
                        state.referenced_names.insert((module.clone(), local));
                    }
                    ExportDef::LocalStatement(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::DefaultExpr(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::ReexportNamed { source, imported } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.requested_exports.insert((target.clone(), imported));
                                state.active_modules.insert(target);
                            }
                        }
                    }
                    ExportDef::ReexportNamespace { source } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.all_exports.insert(target.clone());
                                state.active_modules.insert(target);
                            }
                        }
                    }
                }
            } else {
                for star in &info.stars {
                    if is_compile_time_specifier(&star.source) {
                        continue;
                    }
                    if let Some(target) = resolver.resolve_specifier(&module, &star.source) {
                        if infos.contains_key(&target) {
                            state
                                .requested_exports
                                .insert((target.clone(), export_name.clone()));
                            state.active_modules.insert(target);
                            state.star_used.insert((module.clone(), star.statement));
                        }
                    }
                }
            }
        }

        for module in state.all_exports.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            for (_, definition) in info.exports.clone() {
                match definition {
                    ExportDef::Local(local) => {
                        state.referenced_names.insert((module.clone(), local));
                    }
                    ExportDef::LocalStatement(statement) | ExportDef::DefaultExpr(statement) => {
                        state.active_extra.insert((module.clone(), statement));
                    }
                    ExportDef::ReexportNamed { source, imported } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.requested_exports.insert((target.clone(), imported));
                                state.active_modules.insert(target);
                            }
                        }
                    }
                    ExportDef::ReexportNamespace { source } => {
                        if is_compile_time_specifier(&source) {
                            continue;
                        }
                        if let Some(target) = resolver.resolve_specifier(&module, &source) {
                            if infos.contains_key(&target) {
                                state.all_exports.insert(target.clone());
                                state.active_modules.insert(target);
                            }
                        }
                    }
                }
            }
            for star in &info.stars {
                if is_compile_time_specifier(&star.source) {
                    continue;
                }
                if let Some(target) = resolver.resolve_specifier(&module, &star.source) {
                    if infos.contains_key(&target) {
                        state.all_exports.insert(target.clone());
                        state.active_modules.insert(target);
                        state.star_used.insert((module.clone(), star.statement));
                    }
                }
            }
        }

        // Propagate module dependency edges for active modules.
        for module in state.active_modules.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            for (local, binding) in &info.imports {
                let Some(target) = &binding.target else {
                    continue;
                };
                if !infos.contains_key(target) {
                    continue;
                }
                let target_side_effects = infos
                    .get(target)
                    .map(|target_info| target_info.side_effectful)
                    .unwrap_or(false);
                let referenced = state
                    .referenced_names
                    .contains(&(module.clone(), local.clone()));
                let has_member_receivers = state
                    .member_receivers
                    .iter()
                    .any(|(m, r, _)| *m == module && r == local);
                if binding.is_namespace {
                    if referenced {
                        if state.plain_refs.contains(&(module.clone(), local.clone()))
                            || !has_member_receivers
                        {
                            state.all_exports.insert(target.clone());
                        }
                        for (m, r, property) in &state.member_receivers {
                            if *m == module && r == local {
                                state
                                    .requested_exports
                                    .insert((target.clone(), property.clone()));
                            }
                        }
                        state.active_modules.insert(target.clone());
                    }
                } else if referenced {
                    state
                        .requested_exports
                        .insert((target.clone(), binding.imported.clone()));
                    state.active_modules.insert(target.clone());
                }
                if target_side_effects {
                    state.active_modules.insert(target.clone());
                }
            }
            for (_, target) in &info.dependencies {
                if let Some(target) = target {
                    if infos
                        .get(target)
                        .map(|target_info| target_info.side_effectful)
                        .unwrap_or(false)
                    {
                        state.active_modules.insert(target.clone());
                    }
                }
            }
        }

        // Dynamic imports.
        for (module, specifier) in state.dynamic_imports.clone() {
            if !state.active_modules.contains(&module) {
                continue;
            }
            if let Some(target) = resolver.resolve_specifier(&module, &specifier) {
                if infos.contains_key(&target) {
                    state.active_modules.insert(target.clone());
                    state.all_exports.insert(target);
                }
            }
        }
        if state
            .dynamic_import_unknown
            .iter()
            .any(|module| state.active_modules.contains(module))
        {
            for path in infos.keys() {
                state.active_modules.insert(path.clone());
                state.all_exports.insert(path.clone());
            }
        }

        // Scan all active statements.
        for module in state.active_modules.clone() {
            let Some(info) = infos.get(&module) else {
                continue;
            };
            let snapshot = state.clone();
            let active_indices = info
                .file
                .statements
                .iter()
                .enumerate()
                .filter_map(|(index, _)| {
                    if top_statement_active(info, index, &snapshot, &infos, &purity) {
                        Some(index)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            let mut scanner = Scanner::new(info, &infos, &mut state);
            for index in active_indices {
                scanner.scan_statement(&info.file.statements[index]);
            }
        }

        if state == before {
            break;
        }
    }

    build_output(&entry_key, &infos, &state, &resolver, &purity)
}

fn side_effect_import(source: &StringLiteral, span: Span) -> Statement {
    Statement {
        span,
        kind: StatementKind::Import(ImportDeclaration {
            span,
            annotations: Vec::new(),
            is_type_only: false,
            default_import: None,
            namespace_import: None,
            named_imports: Vec::new(),
            source: source.clone(),
        }),
    }
}

fn exported_specifier_name(specifier: &ExportSpecifier) -> String {
    specifier
        .exported
        .as_ref()
        .map(module_export_name)
        .unwrap_or_else(|| module_export_name(&specifier.local))
}

fn import_specifier_local_name(specifier: &ImportSpecifier) -> String {
    specifier
        .local
        .as_ref()
        .map(|identifier| identifier.name.clone())
        .unwrap_or_else(|| module_export_name(&specifier.imported))
}

struct OutputCtx<'a> {
    info: &'a ModuleInfo,
    state: &'a ShakeState,
    infos: &'a BTreeMap<PathBuf, ModuleInfo>,
    resolver: &'a Resolver,
    purity: &'a BTreeMap<(PathBuf, String), bool>,
}

impl<'a> OutputCtx<'a> {
    fn path(&self) -> &Path {
        &self.info.path
    }

    fn export_requested(&self, name: &str) -> bool {
        self.state.all_exports.contains(&self.info.path)
            || self
                .state
                .requested_exports
                .contains(&(self.info.path.clone(), name.to_owned()))
    }

    fn name_referenced(&self, name: &str) -> bool {
        self.state
            .referenced_names
            .contains(&(self.info.path.clone(), name.to_owned()))
    }

    fn statement_impure(&self, statement: &Statement) -> bool {
        let mut env = PurityEnv::new(self.info, self.purity);
        !env.stmt_pure(statement)
    }

    fn expr_impure(&self, expression: &Expression) -> bool {
        let mut env = PurityEnv::new(self.info, self.purity);
        !env.expr_pure(expression)
    }

    fn side_effect_replacement(
        &self,
        source: &StringLiteral,
        span: Span,
        target: Option<&Path>,
    ) -> Option<Statement> {
        if is_compile_time_specifier(&source.value) {
            return None;
        }
        if let Some(target) = target {
            if self.state.active_modules.contains(target)
                && self
                    .infos
                    .get(target)
                    .map(|info| info.side_effectful)
                    .unwrap_or(false)
            {
                return Some(side_effect_import(source, span));
            }
            return None;
        }
        if is_std_specifier(&source.value) {
            None
        } else {
            Some(side_effect_import(source, span))
        }
    }

    fn prune_import(&self, import: &ImportDeclaration, span: Span) -> Option<Statement> {
        if !import_has_runtime_bindings(import) || is_compile_time_specifier(&import.source.value) {
            return None;
        }
        let target = self
            .resolver
            .resolve_specifier(self.path(), &import.source.value);
        let target_ok = target
            .as_ref()
            .map(|target| self.state.active_modules.contains(target))
            .unwrap_or(true);
        let local_used = |name: &str| self.name_referenced(name);
        let namespace_used = |name: &str| {
            self.name_referenced(name)
                || self
                    .state
                    .plain_refs
                    .contains(&(self.info.path.clone(), name.to_owned()))
                || self
                    .state
                    .member_receivers
                    .iter()
                    .any(|(module, receiver, _)| *module == self.info.path && receiver == name)
        };
        let default_import = import
            .default_import
            .clone()
            .filter(|identifier| local_used(&identifier.name) && target_ok);
        let namespace_import = import
            .namespace_import
            .clone()
            .filter(|identifier| namespace_used(&identifier.name) && target_ok);
        let named_imports = import
            .named_imports
            .iter()
            .filter(|specifier| {
                !specifier.is_type_only
                    && local_used(&import_specifier_local_name(specifier))
                    && target_ok
            })
            .cloned()
            .collect::<Vec<_>>();
        if default_import.is_some() || namespace_import.is_some() || !named_imports.is_empty() {
            return Some(Statement {
                span,
                kind: StatementKind::Import(ImportDeclaration {
                    span,
                    annotations: import.annotations.clone(),
                    is_type_only: false,
                    default_import,
                    namespace_import,
                    named_imports,
                    source: import.source.clone(),
                }),
            });
        }
        self.side_effect_replacement(&import.source, span, target.as_deref())
    }

    fn prune_class(&self, class: &ClassDeclaration) -> ClassDeclaration {
        let mut pruned = class.clone();
        pruned.members = class
            .members
            .iter()
            .filter(|member| {
                class_member_kept(self.info, &class.name.name, member, self.state, self.infos)
            })
            .cloned()
            .collect();
        pruned
    }

    fn prune_variable(
        &self,
        top_index: Option<usize>,
        variable: &VariableStatement,
        nested: bool,
        keep_all: bool,
    ) -> Option<VariableStatement> {
        let extra_active = top_index.is_some_and(|index| {
            self.state
                .active_extra
                .contains(&(self.info.path.clone(), index))
        });
        let declarations = variable
            .declarations
            .iter()
            .filter(|declarator| {
                if variable_declarator_impure(self.info, self.purity, declarator) {
                    return true;
                }
                if extra_active || (nested && keep_all) {
                    return true;
                }
                binding_pattern_names(&declarator.pattern)
                    .iter()
                    .any(|name| {
                        self.name_referenced(name)
                            || (nested && self.state.member_names.contains(name))
                    })
            })
            .cloned()
            .collect::<Vec<_>>();
        if declarations.is_empty() {
            None
        } else {
            let mut pruned = variable.clone();
            pruned.declarations = declarations;
            Some(pruned)
        }
    }

    fn prune_namespace(
        &self,
        namespace: &NamespaceDeclaration,
        inherited_keep_all: bool,
    ) -> NamespaceDeclaration {
        let name = entity_name_first(&namespace.name).unwrap_or_default();
        let opaque = self
            .state
            .plain_refs
            .contains(&(self.info.path.clone(), name.clone()));
        let keep_all = inherited_keep_all
            || opaque
            || export_requests_local_name(self.info, &name, self.state);
        let body = namespace
            .body
            .iter()
            .filter_map(|statement| self.prune_nested_statement(statement, keep_all))
            .collect::<Vec<_>>();
        let mut pruned = namespace.clone();
        pruned.body = body;
        pruned
    }

    fn prune_declare_global(&self, declare_global: &DeclareGlobalDeclaration) -> Option<Statement> {
        let mut body = Vec::new();
        for statement in &declare_global.body {
            match &statement.kind {
                StatementKind::Interface(interface) => {
                    let has_runtime_method = interface.members.iter().any(|member| {
                        let name = interface_member_name(&member.kind).unwrap_or_default();
                        match &member.kind {
                            InterfaceMemberKind::Method(method)
                            | InterfaceMemberKind::Getter(method)
                            | InterfaceMemberKind::Setter(method) => {
                                method.body.is_some()
                                    && (self.state.member_names.contains(&name)
                                        || is_protocol_method(&name))
                            }
                            _ => false,
                        }
                    });
                    if !has_runtime_method {
                        continue;
                    }
                    let members = interface
                        .members
                        .iter()
                        .filter(|member| {
                            let name = interface_member_name(&member.kind).unwrap_or_default();
                            match &member.kind {
                                InterfaceMemberKind::Method(method)
                                | InterfaceMemberKind::Getter(method)
                                | InterfaceMemberKind::Setter(method)
                                    if method.body.is_some() =>
                                {
                                    self.state.member_names.contains(&name)
                                        || is_protocol_method(&name)
                                }
                                _ => true,
                            }
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    let mut pruned = interface.clone();
                    pruned.members = members;
                    body.push(Statement {
                        span: statement.span,
                        kind: StatementKind::Interface(pruned),
                    });
                }
                _ => {
                    if self.statement_impure(statement) {
                        body.push(statement.clone());
                    }
                }
            }
        }
        if body.is_empty() {
            None
        } else {
            let mut pruned = declare_global.clone();
            pruned.body = body;
            Some(Statement {
                span: declare_global.span,
                kind: StatementKind::DeclareGlobal(pruned),
            })
        }
    }

    fn prune_nested_statement(&self, statement: &Statement, keep_all: bool) -> Option<Statement> {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) => {
                    let pruned = self.prune_inner_declaration(usize::MAX, inner, true, keep_all)?;
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::Declaration(Box::new(pruned)),
                        }),
                    })
                }
                ExportKind::DefaultDeclaration(inner) => {
                    let pruned = self.prune_inner_declaration(usize::MAX, inner, true, keep_all)?;
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultDeclaration(Box::new(pruned)),
                        }),
                    })
                }
                ExportKind::DefaultExpression(expression) => {
                    if keep_all || self.expr_impure(expression) {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {
                    if keep_all {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
            },
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if keep_all
                    || self.state.member_names.contains(&name)
                    || self.name_referenced(&name)
                    || self.statement_impure(statement)
                {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Namespace(self.prune_namespace(namespace, keep_all)),
                    })
                } else {
                    None
                }
            }
            _ => {
                if keep_all || self.statement_impure(statement) {
                    let inner =
                        self.prune_inner_declaration(usize::MAX, statement, true, keep_all)?;
                    Some(inner)
                } else {
                    let names = declaration_names_in_statement(statement);
                    if names
                        .iter()
                        .any(|name| self.state.member_names.contains(name))
                    {
                        self.prune_inner_declaration(usize::MAX, statement, true, keep_all)
                    } else if self.statement_impure(statement) {
                        Some(statement.clone())
                    } else {
                        None
                    }
                }
            }
        }
    }

    fn prune_inner_declaration(
        &self,
        index: usize,
        inner: &Statement,
        nested: bool,
        keep_all: bool,
    ) -> Option<Statement> {
        match &inner.kind {
            StatementKind::Function(function) => {
                if function.name.name.is_empty() {
                    return Some(inner.clone());
                }
                if nested {
                    if keep_all
                        || self.state.member_names.contains(&function.name.name)
                        || self.name_referenced(&function.name.name)
                    {
                        return Some(inner.clone());
                    }
                    return None;
                }
                if selected_function_overloads(
                    self.info,
                    &function.name.name,
                    self.state,
                    self.infos,
                )
                .contains(&index)
                    || export_requests_local_name(self.info, &function.name.name, self.state)
                {
                    Some(inner.clone())
                } else {
                    None
                }
            }
            StatementKind::Class(class) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&class.name.name)
                    && !self.name_referenced(&class.name.name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(Statement {
                    span: inner.span,
                    kind: StatementKind::Class(self.prune_class(class)),
                })
            }
            StatementKind::Enum(enum_declaration) => {
                if nested
                    && !keep_all
                    && !self
                        .state
                        .member_names
                        .contains(&enum_declaration.name.name)
                    && !self.name_referenced(&enum_declaration.name.name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Interface(interface) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&interface.name.name)
                    && !self.name_referenced(&interface.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::TypeAlias(alias) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&alias.name.name)
                    && !self.name_referenced(&alias.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Annotation(annotation) => {
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&annotation.name.name)
                    && !self.name_referenced(&annotation.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Macro(macro_declaration) => {
                if nested
                    && !keep_all
                    && !self
                        .state
                        .member_names
                        .contains(&macro_declaration.name.name)
                    && !self.name_referenced(&macro_declaration.name.name)
                {
                    return None;
                }
                Some(inner.clone())
            }
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if nested
                    && !keep_all
                    && !self.state.member_names.contains(&name)
                    && !self.name_referenced(&name)
                    && !self.statement_impure(inner)
                {
                    return None;
                }
                Some(Statement {
                    span: inner.span,
                    kind: StatementKind::Namespace(self.prune_namespace(namespace, keep_all)),
                })
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.prune_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => {
                let top_index = if nested { None } else { Some(index) };
                self.prune_variable(top_index, variable, nested, keep_all)
                    .map(|pruned| Statement {
                        span: inner.span,
                        kind: StatementKind::Variable(pruned),
                    })
            }
            _ => {
                if self.statement_impure(inner) || (nested && keep_all) {
                    Some(inner.clone())
                } else {
                    None
                }
            }
        }
    }

    fn prune_export(
        &self,
        index: usize,
        export: &ExportDeclaration,
        span: Span,
    ) -> Option<Statement> {
        match &export.kind {
            ExportKind::Declaration(inner) => {
                if !declaration_active(self.info, index, inner, self.state, self.infos, self.purity)
                {
                    return None;
                }
                let pruned = self.prune_inner_declaration(index, inner, false, false)?;
                let requested = declaration_names_in_statement(inner)
                    .iter()
                    .any(|name| self.export_requested(name));
                if requested {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::Declaration(Box::new(pruned)),
                        }),
                    })
                } else {
                    Some(pruned)
                }
            }
            ExportKind::DefaultDeclaration(inner) => {
                let requested = self.export_requested("default");
                let impure = self.statement_impure(inner);
                if !requested && !impure {
                    return None;
                }
                let pruned = self.prune_inner_declaration(index, inner, false, false)?;
                if requested {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultDeclaration(Box::new(pruned)),
                        }),
                    })
                } else {
                    Some(pruned)
                }
            }
            ExportKind::DefaultExpression(expression) => {
                if self.export_requested("default") {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::DefaultExpression(expression.clone()),
                        }),
                    })
                } else if self.expr_impure(expression) {
                    Some(Statement {
                        span,
                        kind: StatementKind::Expression(ExpressionStatement {
                            span,
                            has_semicolon: true,
                            expression: expression.clone(),
                        }),
                    })
                } else {
                    None
                }
            }
            ExportKind::Named {
                is_type_only,
                specifiers,
                source,
            } => {
                if *is_type_only || !named_export_has_runtime_specifier(specifiers) {
                    return None;
                }
                if let Some(source) = source {
                    let target = self.resolver.resolve_specifier(self.path(), &source.value);
                    let compile_time = is_compile_time_specifier(&source.value);
                    let target_ok = !compile_time
                        && target
                            .as_ref()
                            .map(|target| self.state.active_modules.contains(target))
                            .unwrap_or(true);
                    let kept = specifiers
                        .iter()
                        .filter(|specifier| {
                            !specifier.is_type_only
                                && target_ok
                                && self.export_requested(&exported_specifier_name(specifier))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if !kept.is_empty() {
                        Some(Statement {
                            span,
                            kind: StatementKind::Export(ExportDeclaration {
                                span: export.span,
                                kind: ExportKind::Named {
                                    is_type_only: false,
                                    specifiers: kept,
                                    source: Some(source.clone()),
                                },
                            }),
                        })
                    } else {
                        self.side_effect_replacement(source, span, target.as_deref())
                    }
                } else {
                    let kept = specifiers
                        .iter()
                        .filter(|specifier| {
                            !specifier.is_type_only
                                && self.export_requested(&exported_specifier_name(specifier))
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if kept.is_empty() {
                        None
                    } else {
                        Some(Statement {
                            span,
                            kind: StatementKind::Export(ExportDeclaration {
                                span: export.span,
                                kind: ExportKind::Named {
                                    is_type_only: false,
                                    specifiers: kept,
                                    source: None,
                                },
                            }),
                        })
                    }
                }
            }
            ExportKind::All {
                is_type_only,
                namespace,
                source,
            } => {
                if *is_type_only {
                    return None;
                }
                let target = self.resolver.resolve_specifier(self.path(), &source.value);
                let compile_time = is_compile_time_specifier(&source.value);
                let target_ok = !compile_time
                    && target
                        .as_ref()
                        .map(|target| self.state.active_modules.contains(target))
                        .unwrap_or(true);
                let used = if let Some(namespace) = namespace {
                    self.export_requested(&module_export_name(namespace))
                } else {
                    self.state
                        .star_used
                        .contains(&(self.info.path.clone(), index))
                        || self.state.all_exports.contains(&self.info.path)
                };
                if used && target_ok {
                    Some(Statement {
                        span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export.span,
                            kind: ExportKind::All {
                                is_type_only: false,
                                namespace: namespace.clone(),
                                source: source.clone(),
                            },
                        }),
                    })
                } else {
                    self.side_effect_replacement(source, span, target.as_deref())
                }
            }
        }
    }

    fn prune_top_statement(&self, index: usize, statement: &Statement) -> Option<Statement> {
        let path = self.path();
        match &statement.kind {
            StatementKind::Import(import) => self.prune_import(import, statement.span),
            StatementKind::Export(export) => self.prune_export(index, export, statement.span),
            StatementKind::Function(function) => {
                if function.name.name.is_empty() {
                    if self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    {
                        Some(statement.clone())
                    } else {
                        None
                    }
                } else if selected_function_overloads(
                    self.info,
                    &function.name.name,
                    self.state,
                    self.infos,
                )
                .contains(&index)
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Class(class) => {
                let active = class.name.name.is_empty()
                    || self.name_referenced(&class.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure.get(index).copied().unwrap_or(false);
                if active {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Class(self.prune_class(class)),
                    })
                } else {
                    None
                }
            }
            StatementKind::Enum(enum_declaration) => {
                if self.name_referenced(&enum_declaration.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure[index]
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Interface(interface) => {
                if self.name_referenced(&interface.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::TypeAlias(alias) => {
                if self.name_referenced(&alias.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Annotation(annotation) => {
                if self.name_referenced(&annotation.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Macro(macro_declaration) => {
                if self.name_referenced(&macro_declaration.name.name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    Some(statement.clone())
                } else {
                    None
                }
            }
            StatementKind::Namespace(namespace) => {
                let name = entity_name_first(&namespace.name).unwrap_or_default();
                if self.name_referenced(&name)
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                    || self.info.stmt_impure[index]
                {
                    Some(Statement {
                        span: statement.span,
                        kind: StatementKind::Namespace(self.prune_namespace(namespace, false)),
                    })
                } else {
                    None
                }
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.prune_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => self
                .prune_variable(Some(index), variable, false, false)
                .map(|pruned| Statement {
                    span: statement.span,
                    kind: StatementKind::Variable(pruned),
                }),
            StatementKind::Empty => None,
            _ => {
                let impure = self
                    .info
                    .stmt_impure
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| self.statement_impure(statement));
                if impure
                    || self
                        .state
                        .active_extra
                        .contains(&(self.info.path.clone(), index))
                {
                    let _ = path;
                    Some(statement.clone())
                } else {
                    None
                }
            }
        }
    }
}

fn build_output(
    entry: &Path,
    infos: &BTreeMap<PathBuf, ModuleInfo>,
    state: &ShakeState,
    resolver: &Resolver,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> BTreeMap<PathBuf, SourceFile> {
    let mut output = BTreeMap::new();
    for (path, info) in infos {
        if !state.active_modules.contains(path) && path != entry {
            continue;
        }
        let ctx = OutputCtx {
            info,
            state,
            infos,
            resolver,
            purity,
        };
        let statements = info
            .file
            .statements
            .iter()
            .enumerate()
            .filter_map(|(index, statement)| ctx.prune_top_statement(index, statement))
            .collect::<Vec<_>>();
        let mut file = info.file.clone();
        file.statements = statements;
        output.insert(path.clone(), file);
    }
    output
}
