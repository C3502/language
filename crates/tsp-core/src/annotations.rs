mod constant_strings;
pub(crate) mod metadata;
pub(crate) mod nominal;
use crate::project::LinkedType;
pub(crate) use constant_strings::ConstantStrings;
use metadata::{AnnotationSite, EffectiveAnnotation, ModuleAnnotations};
use nominal::DeclarationScope;

use crate::ast::*;
use crate::compile_time::{
    callee_contains_optional_link, chain_receiver, evaluate_call_arguments, ChainValue,
};
use crate::diagnostic::Diagnostic;
use crate::evaluation::EvalArray;
use crate::project::{
    LinkedExport, LinkedImportEnvironment, LinkedNamespace, LinkedProject, LinkedQuoteBinding,
    LinkedValue,
};
use crate::span::Span;
use crate::stdlib;
use std::collections::{HashMap, HashSet};

const ANNOTATION_PARAMETER_TYPE_CODE: &str = "annotation-parameter-type";
const ANNOTATION_CONSTRUCTOR_CODE: &str = "annotation-constructor";
const MACRO_TARGET_TYPE_CODE: &str = "macro-target-type";
const MACRO_RETURN_TYPE_CODE: &str = "macro-return-type";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::enum_variant_names)]
pub enum AnnotationTarget {
    ClassDeclaration,
    ClassMethodDeclaration,
    ClassMethodParameterDeclaration,
    ClassGetterDeclaration,
    ClassSetterDeclaration,
    ClassFieldDeclaration,
    InterfaceDeclaration,
    InterfaceMethodDeclaration,
    InterfaceMethodParameterDeclaration,
    InterfaceGetterDeclaration,
    InterfaceSetterDeclaration,
    InterfaceFieldDeclaration,
    EnumDeclaration,
    FunctionDeclaration,
    FunctionParameterDeclaration,
}

impl AnnotationTarget {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "ClassDeclaration" => Self::ClassDeclaration,
            "ClassMethodDeclaration" => Self::ClassMethodDeclaration,
            "ClassMethodParameterDeclaration" => Self::ClassMethodParameterDeclaration,
            "ClassGetterDeclaration" => Self::ClassGetterDeclaration,
            "ClassSetterDeclaration" => Self::ClassSetterDeclaration,
            "ClassFieldDeclaration" => Self::ClassFieldDeclaration,
            "InterfaceDeclaration" => Self::InterfaceDeclaration,
            "InterfaceMethodDeclaration" => Self::InterfaceMethodDeclaration,
            "InterfaceMethodParameterDeclaration" => Self::InterfaceMethodParameterDeclaration,
            "InterfaceGetterDeclaration" => Self::InterfaceGetterDeclaration,
            "InterfaceSetterDeclaration" => Self::InterfaceSetterDeclaration,
            "InterfaceFieldDeclaration" => Self::InterfaceFieldDeclaration,
            "EnumDeclaration" => Self::EnumDeclaration,
            "FunctionDeclaration" => Self::FunctionDeclaration,
            "FunctionParameterDeclaration" => Self::FunctionParameterDeclaration,
            _ => return None,
        })
    }

    fn description(self) -> &'static str {
        match self {
            Self::ClassDeclaration => "class declaration",
            Self::ClassMethodDeclaration => "class method declaration",
            Self::ClassMethodParameterDeclaration => "class method parameter declaration",
            Self::ClassGetterDeclaration => "class getter declaration",
            Self::ClassSetterDeclaration => "class setter declaration",
            Self::ClassFieldDeclaration => "class field declaration",
            Self::InterfaceDeclaration => "interface declaration",
            Self::InterfaceMethodDeclaration => "interface method declaration",
            Self::InterfaceMethodParameterDeclaration => "interface method parameter declaration",
            Self::InterfaceGetterDeclaration => "interface getter declaration",
            Self::InterfaceSetterDeclaration => "interface setter declaration",
            Self::InterfaceFieldDeclaration => "interface field declaration",
            Self::EnumDeclaration => "enum declaration",
            Self::FunctionDeclaration => "function declaration",
            Self::FunctionParameterDeclaration => "function parameter declaration",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UserAnnotationRule {
    pub(crate) identity: String,
    pub(crate) targets: Option<HashSet<AnnotationTarget>>,
    pub(crate) retention: AnnotationRetention,
    pub(crate) inherited: bool,
    pub(crate) repeatable: bool,
    pub(crate) required_parameters: usize,
    pub(crate) maximum_parameters: Option<usize>,
    pub(crate) parameters: Vec<AnnotationParameterRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationRetention {
    Source,
    Binary,
    Runtime,
}

impl AnnotationRetention {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Source" => Self::Source,
            "Binary" => Self::Binary,
            "Runtime" => Self::Runtime,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AnnotationParameterRule {
    pub(crate) type_node: Option<TypeNode>,
    default_value: Option<AnnotationDefault>,
    pub(crate) is_optional: bool,
    pub(crate) is_rest: bool,
}

#[derive(Debug, Clone)]
enum AnnotationDefault {
    Value(ConstantValue),
    Deferred(std::sync::Arc<Expression>),
}

#[derive(Debug, Clone)]
pub(crate) struct LinkedAnnotation {
    pub(crate) declaration: AnnotationDeclaration,
    pub(crate) rule: UserAnnotationRule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinMacro {
    Transparent,
    Evaluation,
    Platform,
    Architecture,
}

impl BuiltinMacro {
    pub(crate) fn std_declaration(name: &str) -> Option<Self> {
        stdlib::export("std", name).and_then(|export| Self::from_std_identity(export.identity))
    }

    fn from_std_identity(identity: &str) -> Option<Self> {
        Some(match identity {
            "std:BuiltinMacro.Transparent" => Self::Transparent,
            "std:BuiltinMacro.Evaluation" => Self::Evaluation,
            "std:BuiltinMacro.Platform" => Self::Platform,
            "std:BuiltinMacro.Architecture" => Self::Architecture,
            _ => return None,
        })
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Transparent => "Transparent",
            Self::Evaluation => "Evaluation",
            Self::Platform => "Platform",
            Self::Architecture => "Architecture",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MetaAnnotation {
    Target,
    Retention,
    Repeatable,
    Inherited,
}

impl MetaAnnotation {
    fn from_std_identity(identity: &str) -> Option<Self> {
        Some(match identity {
            "std:MetaAnnotation.Target" => Self::Target,
            "std:MetaAnnotation.Retention" => Self::Retention,
            "std:MetaAnnotation.Repeatable" => Self::Repeatable,
            "std:MetaAnnotation.Inherited" => Self::Inherited,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StdEnum {
    AnnotationTarget,
    RetentionPolicy,
    EvaluationTarget,
    PlatformTarget,
    ArchitectureTarget,
}

impl StdEnum {
    pub(crate) fn from_std_export(name: &str) -> Option<Self> {
        Some(match name {
            "AnnotationTarget" => Self::AnnotationTarget,
            "RetentionPolicy" => Self::RetentionPolicy,
            "EvaluationTarget" => Self::EvaluationTarget,
            "PlatformTarget" => Self::PlatformTarget,
            "ArchitectureTarget" => Self::ArchitectureTarget,
            _ => return None,
        })
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::AnnotationTarget => "AnnotationTarget",
            Self::RetentionPolicy => "RetentionPolicy",
            Self::EvaluationTarget => "EvaluationTarget",
            Self::PlatformTarget => "PlatformTarget",
            Self::ArchitectureTarget => "ArchitectureTarget",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum AnnotationNamespace {
    Std(&'static str),
    Project(LinkedNamespace),
    Local(HashMap<String, AnnotationSymbol>),
}

impl AnnotationNamespace {
    fn resolve_member(&self, name: &str) -> AnnotationSymbol {
        match self {
            Self::Std("std") => std_annotation_symbol(name),
            Self::Std("std/ast") if name == "Diagnostic" => AnnotationSymbol::Diagnostic,
            Self::Std(_) => AnnotationSymbol::Unknown,
            Self::Project(namespace) => namespace
                .members
                .get(name)
                .map_or(AnnotationSymbol::Unknown, symbol_from_linked_export),
            Self::Local(members) => members
                .get(name)
                .cloned()
                .unwrap_or(AnnotationSymbol::Unknown),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum AnnotationSymbol {
    UserAnnotation(UserAnnotationRule),
    Macro,
    BuiltinMacro(BuiltinMacro),
    StdEnum(StdEnum),
    MetaAnnotation(MetaAnnotation),
    Namespace(AnnotationNamespace),
    Diagnostic,
    External,
    Unknown,
}

#[derive(Debug, Clone)]
enum ConstantImport {
    Prelude(&'static str),
    StdNamespace,
    ProjectNamespace(HashMap<String, Self>),
    Other,
}

impl ConstantImport {
    fn from_linked_export(export: &LinkedExport) -> Option<Self> {
        if let LinkedValue::Class { canonical, .. } = export.value.as_ref()? {
            if let Some(name) = crate::project::std_prelude_class_name(canonical) {
                return Some(Self::Prelude(name));
            }
        }
        Some(Self::from_linked_namespace(
            &export.namespace.as_ref()?.members,
        ))
    }

    fn from_linked_namespace(exports: &std::collections::BTreeMap<String, LinkedExport>) -> Self {
        Self::ProjectNamespace(
            exports
                .iter()
                .filter_map(|(name, export)| {
                    Some((name.clone(), Self::from_linked_export(export)?))
                })
                .collect(),
        )
    }

    fn resolve(&self, members: &[&str]) -> Option<&'static str> {
        match (self, members) {
            (Self::Prelude(name), []) => std_prelude_value(name),
            (Self::StdNamespace, [name]) => std_prelude_value(name),
            (Self::ProjectNamespace(exports), [first, rest @ ..]) => {
                exports.get(*first)?.resolve(rest)
            }
            _ => None,
        }
    }
}

fn std_prelude_value(name: &str) -> Option<&'static str> {
    if !stdlib::PRELUDE_VALUES.contains(&name) {
        return None;
    }
    let module = crate::project::standard_declaration_module("std")?;
    let LinkedValue::Class { canonical, .. } = module.exports.get(name)?.value.as_ref()? else {
        return None;
    };
    crate::project::std_prelude_class_name(canonical)
}

fn callee_path<'a>(callee: &'a Expression, members: &mut Vec<&'a str>) -> Option<&'a Identifier> {
    let (object, member) = match &strip_parenthesized(callee).kind {
        ExpressionKind::Identifier(identifier) => return Some(identifier),
        ExpressionKind::Member {
            object, property, ..
        } => (object, property.name.as_str()),
        ExpressionKind::Index { object, index, .. } => {
            let ExpressionKind::StringLiteral(property) = &index.kind else {
                return None;
            };
            (object, property.value.as_str())
        }
        _ => return None,
    };
    let root = callee_path(object, members)?;
    members.push(member);
    Some(root)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AnnotationSemantics {
    rules: HashMap<String, UserAnnotationRule>,
    macros: HashSet<String>,
    builtin_macros: HashMap<String, BuiltinMacro>,
    meta_annotations: HashMap<String, MetaAnnotation>,
    std_enums: HashMap<String, StdEnum>,
    macro_context_imports: HashSet<String>,
    ast_value_namespaces: HashSet<String>,
    namespaces: HashMap<String, AnnotationNamespace>,
    unresolved_relative_imports: HashSet<String>,
    constant_imports: HashMap<String, ConstantImport>,
    quote_project: Option<LinkedProject>,
    module_path: std::path::PathBuf,
}

impl AnnotationSemantics {
    pub(crate) fn is_annotation_name(&self, name: &str) -> bool {
        self.rules.contains_key(name)
            || self.macros.contains(name)
            || self.builtin_macros.contains_key(name)
            || self.meta_annotations.contains_key(name)
    }

    pub(crate) fn from_source(
        source_file: &SourceFile,
        imports: Option<&LinkedImportEnvironment>,
    ) -> Self {
        let mut semantics = Self::default();
        if let Some(imports) = imports {
            semantics.quote_project = Some(imports.project.clone());
            semantics.module_path = imports.current.clone();
        }
        semantics.collect_constant_imports(&source_file.statements, imports);
        semantics.collect_import_bindings(&source_file.statements, imports);
        semantics.collect_local_declarations(
            &source_file.statements,
            &source_file.statements,
            imports,
            source_file.is_standard_library(),
        );
        semantics.collect_local_namespaces(
            &source_file.statements,
            &source_file.statements,
            imports,
        );
        semantics
    }

    pub(crate) fn prelude_callee(
        &self,
        callee: &Expression,
        is_shadowed: impl FnOnce(&str) -> bool,
    ) -> Option<&'static str> {
        let mut members = Vec::new();
        let root = callee_path(callee, &mut members)?;
        let name = root.name.as_str();
        if let Some(origin) = root.quote_origin.as_deref() {
            match origin.module {
                QuoteModule::Local => {}
                QuoteModule::Prelude => {
                    return if members.is_empty() {
                        std_prelude_value(name)
                    } else {
                        None
                    };
                }
                _ => return None,
            }
        }
        if is_shadowed(name) {
            return None;
        }
        match self.constant_imports.get(name) {
            Some(binding) => binding.resolve(&members),
            None if members.is_empty() => std_prelude_value(name),
            None => None,
        }
    }

    fn collect_constant_imports(
        &mut self,
        statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            if import.is_type_only {
                continue;
            }
            if let Some(namespace) = &import.namespace_import {
                let binding = if import.source.value == "std" {
                    ConstantImport::StdNamespace
                } else {
                    imports
                        .and_then(|imports| imports.namespaces.get(&namespace.name))
                        .filter(|binding| !binding.type_only)
                        .map_or(ConstantImport::Other, |binding| {
                            ConstantImport::from_linked_namespace(&binding.module.exports)
                        })
                };
                self.constant_imports
                    .insert(namespace.name.clone(), binding);
            }
            if let Some(default) = &import.default_import {
                self.insert_constant_import(&default.name, None, imports);
            }
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(local) = specifier
                    .local
                    .as_ref()
                    .or_else(|| specifier.imported.as_identifier())
                else {
                    continue;
                };
                let standard = (import.source.value == "std")
                    .then(|| stdlib::export("std", &module_export_name(&specifier.imported)))
                    .flatten()
                    .filter(|export| export.has_value())
                    .map(|export| export.name);
                self.insert_constant_import(&local.name, standard, imports);
            }
        }
    }

    fn insert_constant_import(
        &mut self,
        local: &str,
        standard_name: Option<&'static str>,
        imports: Option<&LinkedImportEnvironment>,
    ) {
        let binding = standard_name
            .map(ConstantImport::Prelude)
            .or_else(|| {
                let binding = imports?
                    .named
                    .get(local)
                    .filter(|binding| !binding.type_only)?;
                ConstantImport::from_linked_export(&binding.export)
            })
            .unwrap_or(ConstantImport::Other);
        self.constant_imports.insert(local.to_owned(), binding);
    }

    pub(crate) fn builtin_macro_for_annotation(
        &self,
        annotation: &Annotation,
    ) -> Option<BuiltinMacro> {
        match self.resolve_annotation(&annotation.name) {
            AnnotationSymbol::BuiltinMacro(builtin) => Some(builtin),
            _ => None,
        }
    }

    pub(crate) fn is_builtin_macro_annotation(
        &self,
        annotation: &Annotation,
        builtin: BuiltinMacro,
    ) -> bool {
        self.builtin_macro_for_annotation(annotation) == Some(builtin)
    }

    pub(crate) fn macro_context_binding<'a>(&self, callee: &'a Expression) -> Option<&'a str> {
        let namespace_binding = |object: &'a Expression| {
            let ExpressionKind::Identifier(identifier) = &strip_parenthesized(object).kind else {
                return None;
            };
            self.ast_value_namespaces
                .contains(&identifier.name)
                .then_some(identifier.name.as_str())
        };
        match &strip_parenthesized(callee).kind {
            ExpressionKind::Identifier(identifier)
                if self.macro_context_imports.contains(&identifier.name) =>
            {
                Some(&identifier.name)
            }
            ExpressionKind::Member {
                object, property, ..
            } if property.name == "useMacroContext" => namespace_binding(object),
            ExpressionKind::Index { object, index, .. } if matches!(&strip_parenthesized(index).kind, ExpressionKind::StringLiteral(key) if key.value == "useMacroContext") => {
                namespace_binding(object)
            }
            _ => None,
        }
    }

    pub(crate) fn resolve_annotation(&self, name: &EntityName) -> AnnotationSymbol {
        let Some((first, rest)) = name.segments.split_first() else {
            return AnnotationSymbol::Unknown;
        };
        if let Some(origin) = first.quote_origin.as_deref() {
            match &origin.module {
                QuoteModule::Local => {}
                QuoteModule::Linked(path) => {
                    let binding = self
                        .quote_project
                        .as_ref()
                        .and_then(|project| project.quote_scope_binding(path, &first.name));
                    return Self::resolve_quoted_annotation(binding, rest);
                }
                QuoteModule::Prelude if first.name == "Diagnostic" && rest.is_empty() => {
                    return AnnotationSymbol::Diagnostic;
                }
                QuoteModule::Prelude | QuoteModule::Unlinked(_) | QuoteModule::CompileTimeOnly => {
                    return AnnotationSymbol::Unknown;
                }
            }
        }
        if rest.is_empty() {
            return self.resolve_simple_symbol(&first.name);
        }
        let Some(namespace) = self.namespaces.get(&first.name) else {
            return if self.unresolved_relative_imports.contains(&first.name) {
                AnnotationSymbol::External
            } else {
                AnnotationSymbol::Unknown
            };
        };
        let mut symbol = AnnotationSymbol::Namespace(namespace.clone());
        for segment in rest {
            let AnnotationSymbol::Namespace(namespace) = symbol else {
                return AnnotationSymbol::Unknown;
            };
            symbol = namespace.resolve_member(&segment.name);
        }
        symbol
    }

    fn resolve_quoted_annotation(
        binding: Option<LinkedQuoteBinding>,
        rest: &[Identifier],
    ) -> AnnotationSymbol {
        let mut symbol = match binding {
            Some(LinkedQuoteBinding::Named { import, .. }) if !import.type_only => {
                symbol_from_linked_export(&import.export)
            }
            Some(LinkedQuoteBinding::Namespace(import)) if !import.type_only => {
                AnnotationSymbol::Namespace(AnnotationNamespace::Project(LinkedNamespace {
                    members: import.module.exports.clone(),
                }))
            }
            Some(LinkedQuoteBinding::Standard {
                specifier,
                member,
                type_only: false,
            }) => {
                return match (specifier.as_str(), member.as_deref(), rest) {
                    ("std", Some(member), []) => std_annotation_symbol(member),
                    ("std", None, [member]) => std_annotation_symbol(&member.name),
                    ("std/ast", Some("Diagnostic"), []) => AnnotationSymbol::Diagnostic,
                    ("std/ast", None, [member]) if member.name == "Diagnostic" => {
                        AnnotationSymbol::Diagnostic
                    }
                    _ => AnnotationSymbol::Unknown,
                };
            }
            _ => return AnnotationSymbol::Unknown,
        };
        for segment in rest {
            let AnnotationSymbol::Namespace(namespace) = symbol else {
                return AnnotationSymbol::Unknown;
            };
            symbol = namespace.resolve_member(&segment.name);
        }
        symbol
    }

    pub(crate) fn std_enum_member<'a>(
        &self,
        expression: &'a Expression,
        expected: StdEnum,
    ) -> Option<&'a str> {
        let expression = strip_parenthesized(expression);
        let ExpressionKind::Member {
            object, property, ..
        } = &expression.kind
        else {
            return None;
        };
        matches!(
            self.resolve_expression_symbol(object),
            AnnotationSymbol::StdEnum(actual) if actual == expected
        )
        .then_some(property.name.as_str())
    }

    fn resolve_simple_symbol(&self, name: &str) -> AnnotationSymbol {
        if let Some(rule) = self.rules.get(name) {
            return AnnotationSymbol::UserAnnotation(rule.clone());
        }
        if self.macros.contains(name) {
            return AnnotationSymbol::Macro;
        }
        if let Some(builtin) = self.builtin_macros.get(name) {
            return AnnotationSymbol::BuiltinMacro(*builtin);
        }
        if let Some(meta) = self.meta_annotations.get(name) {
            return AnnotationSymbol::MetaAnnotation(*meta);
        }
        if name == "Diagnostic" {
            return AnnotationSymbol::Diagnostic;
        }
        if self.unresolved_relative_imports.contains(name) {
            return AnnotationSymbol::External;
        }
        AnnotationSymbol::Unknown
    }

    fn resolve_expression_symbol(&self, expression: &Expression) -> AnnotationSymbol {
        match &strip_parenthesized(expression).kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(origin) = identifier.quote_origin.as_deref() {
                    if let QuoteModule::Linked(path) = &origin.module {
                        let binding = self.quote_project.as_ref().and_then(|project| {
                            project.quote_scope_binding(path, &identifier.name)
                        });
                        return Self::resolve_quoted_annotation(binding, &[]);
                    }
                    if origin.module != QuoteModule::Local {
                        return AnnotationSymbol::Unknown;
                    }
                }
                self.std_enums
                    .get(&identifier.name)
                    .copied()
                    .map(AnnotationSymbol::StdEnum)
                    .or_else(|| {
                        self.namespaces
                            .get(&identifier.name)
                            .cloned()
                            .map(AnnotationSymbol::Namespace)
                    })
                    .unwrap_or(AnnotationSymbol::Unknown)
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let AnnotationSymbol::Namespace(namespace) = self.resolve_expression_symbol(object)
                else {
                    return AnnotationSymbol::Unknown;
                };
                namespace.resolve_member(&property.name)
            }
            _ => AnnotationSymbol::Unknown,
        }
    }

    fn insert_linked_named_import(&mut self, local: &str, imports: &LinkedImportEnvironment) {
        if let Some(binding) = imports.named.get(local) {
            if !binding.type_only {
                self.insert_imported_symbol(
                    local.to_owned(),
                    symbol_from_linked_export(&binding.export),
                );
                return;
            }
        }
        self.unresolved_relative_imports.insert(local.to_owned());
    }

    fn collect_import_bindings(
        &mut self,
        statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            if let StatementKind::Import(import) = &statement.kind {
                let specifier = import.source.value.as_str();
                match specifier {
                    "std" => {
                        if import.is_type_only {
                            continue;
                        }
                        if let Some(namespace) = &import.namespace_import {
                            self.namespaces
                                .insert(namespace.name.clone(), AnnotationNamespace::Std("std"));
                        }
                        for specifier in &import.named_imports {
                            if specifier.is_type_only {
                                continue;
                            }
                            let imported = module_export_name(&specifier.imported);
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            self.insert_imported_symbol(
                                local.name.clone(),
                                std_annotation_symbol(&imported),
                            );
                        }
                    }
                    "std/ast" => {
                        if let Some(namespace) = &import.namespace_import {
                            self.namespaces.insert(
                                namespace.name.clone(),
                                AnnotationNamespace::Std("std/ast"),
                            );
                            if !import.is_type_only {
                                self.ast_value_namespaces.insert(namespace.name.clone());
                            }
                        }
                        for specifier in &import.named_imports {
                            let imported = module_export_name(&specifier.imported);
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            if imported == "useMacroContext"
                                && !import.is_type_only
                                && !specifier.is_type_only
                            {
                                self.macro_context_imports.insert(local.name.clone());
                            }
                        }
                    }
                    _ if stdlib::is_std_specifier(specifier) => {}
                    _ => {
                        let Some(imports) = imports else {
                            if let Some(namespace) = &import.namespace_import {
                                self.unresolved_relative_imports
                                    .insert(namespace.name.clone());
                            }
                            if let Some(default) = &import.default_import {
                                self.unresolved_relative_imports
                                    .insert(default.name.clone());
                            }
                            for specifier in &import.named_imports {
                                let imported = module_export_name(&specifier.imported);
                                let local = specifier
                                    .local
                                    .as_ref()
                                    .map_or(imported, |local| local.name.clone());
                                self.unresolved_relative_imports.insert(local);
                            }
                            continue;
                        };
                        if let Some(default) = &import.default_import {
                            self.insert_linked_named_import(&default.name, imports);
                        }
                        if let Some(namespace) = &import.namespace_import {
                            if let Some(binding) = imports
                                .namespaces
                                .get(&namespace.name)
                                .filter(|binding| !binding.type_only)
                            {
                                self.namespaces.insert(
                                    namespace.name.clone(),
                                    AnnotationNamespace::Project(LinkedNamespace {
                                        members: binding.module.exports.clone(),
                                    }),
                                );
                            } else {
                                self.unresolved_relative_imports
                                    .insert(namespace.name.clone());
                            }
                        }
                        for specifier in &import.named_imports {
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            self.insert_linked_named_import(&local.name, imports);
                        }
                    }
                }
            }
            for child in statement_child_statements(statement) {
                self.collect_import_bindings(std::slice::from_ref(child), imports);
            }
        }
    }

    fn insert_imported_symbol(&mut self, name: String, symbol: AnnotationSymbol) {
        match symbol {
            AnnotationSymbol::UserAnnotation(rule) => {
                self.rules.insert(name, rule);
            }
            AnnotationSymbol::Macro => {
                self.macros.insert(name);
            }
            AnnotationSymbol::BuiltinMacro(builtin) => {
                self.builtin_macros.insert(name, builtin);
            }
            AnnotationSymbol::StdEnum(std_enum) => {
                self.std_enums.insert(name, std_enum);
            }
            AnnotationSymbol::MetaAnnotation(meta) => {
                self.meta_annotations.insert(name, meta);
            }
            AnnotationSymbol::Namespace(namespace) => {
                self.namespaces.insert(name, namespace);
            }
            AnnotationSymbol::Diagnostic
            | AnnotationSymbol::External
            | AnnotationSymbol::Unknown => {}
        }
    }

    fn collect_local_declarations(
        &mut self,
        statements: &[Statement],
        root_statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
        standard_library: bool,
    ) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Annotation(annotation) => {
                    self.rules.insert(
                        annotation.name.name.clone(),
                        annotation_rule_from_declaration(annotation, root_statements, imports),
                    );
                }
                StatementKind::Macro(macro_declaration) => {
                    let builtin = standard_library
                        .then(|| BuiltinMacro::std_declaration(&macro_declaration.name.name))
                        .flatten();
                    if let Some(builtin) = builtin {
                        self.builtin_macros
                            .insert(macro_declaration.name.name.clone(), builtin);
                    } else {
                        self.macros.insert(macro_declaration.name.name.clone());
                    }
                }
                _ => {}
            }
            for child in statement_child_statements(statement) {
                self.collect_local_declarations(
                    std::slice::from_ref(child),
                    root_statements,
                    imports,
                    standard_library,
                );
            }
        }
    }

    fn collect_local_namespaces(
        &mut self,
        statements: &[Statement],
        root_statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            if let StatementKind::Namespace(namespace) = &statement.kind {
                let members =
                    collect_exported_namespace_symbols(&namespace.body, root_statements, imports);
                insert_local_namespace(&mut self.namespaces, &namespace.name.segments, members);
            }
        }
    }
}

fn std_annotation_symbol(name: &str) -> AnnotationSymbol {
    let Some(export) = stdlib::export("std", name) else {
        return AnnotationSymbol::Unknown;
    };
    std_annotation_symbol_for_export(&export)
}

fn std_annotation_symbol_for_export(export: &stdlib::StdExport) -> AnnotationSymbol {
    if let Some(builtin) = BuiltinMacro::from_std_identity(export.identity) {
        return AnnotationSymbol::BuiltinMacro(builtin);
    }
    if let Some(meta) = MetaAnnotation::from_std_identity(export.identity) {
        return AnnotationSymbol::MetaAnnotation(meta);
    }
    StdEnum::from_std_export(export.name)
        .map(AnnotationSymbol::StdEnum)
        .unwrap_or(AnnotationSymbol::Unknown)
}

fn symbol_from_linked_export(export: &LinkedExport) -> AnnotationSymbol {
    let Some(value) = &export.value else {
        return AnnotationSymbol::Unknown;
    };
    if let Some(standard) = export.origin.as_deref().and_then(|identity| {
        stdlib::module_exports("std")?
            .iter()
            .find(|candidate| candidate.identity == identity)
    }) {
        return std_annotation_symbol_for_export(standard);
    }
    match value {
        LinkedValue::Annotation(annotation) => {
            AnnotationSymbol::UserAnnotation(annotation.rule.clone())
        }
        LinkedValue::Macro(_) => AnnotationSymbol::Macro,
        _ => match &export.namespace {
            Some(namespace) => {
                AnnotationSymbol::Namespace(AnnotationNamespace::Project(namespace.clone()))
            }
            None => AnnotationSymbol::Unknown,
        },
    }
}

fn collect_exported_namespace_symbols(
    statements: &[Statement],
    root_statements: &[Statement],
    imports: Option<&LinkedImportEnvironment>,
) -> HashMap<String, AnnotationSymbol> {
    let mut symbols = HashMap::new();
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        let declaration = match &export.kind {
            ExportKind::Declaration(declaration) => declaration.as_ref(),
            ExportKind::DefaultDeclaration(_)
            | ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => continue,
        };
        match &declaration.kind {
            StatementKind::Annotation(annotation) => {
                symbols.insert(
                    annotation.name.name.clone(),
                    AnnotationSymbol::UserAnnotation(annotation_rule_from_declaration(
                        annotation,
                        root_statements,
                        imports,
                    )),
                );
            }
            StatementKind::Macro(macro_declaration) => {
                symbols.insert(macro_declaration.name.name.clone(), AnnotationSymbol::Macro);
            }
            StatementKind::Namespace(namespace) => {
                symbols.insert(
                    namespace
                        .name
                        .segments
                        .last()
                        .map_or_else(String::new, |segment| segment.name.clone()),
                    AnnotationSymbol::Namespace(AnnotationNamespace::Local(
                        collect_exported_namespace_symbols(
                            &namespace.body,
                            root_statements,
                            imports,
                        ),
                    )),
                );
            }
            _ => {}
        }
    }
    symbols
}

fn insert_local_namespace(
    namespaces: &mut HashMap<String, AnnotationNamespace>,
    segments: &[Identifier],
    members: HashMap<String, AnnotationSymbol>,
) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    if rest.is_empty() {
        namespaces.insert(first.name.clone(), AnnotationNamespace::Local(members));
        return;
    }
    let entry = namespaces
        .entry(first.name.clone())
        .or_insert_with(|| AnnotationNamespace::Local(HashMap::new()));
    let AnnotationNamespace::Local(existing) = entry else {
        return;
    };
    let mut nested = HashMap::new();
    insert_local_namespace(&mut nested, rest, members);
    for (name, namespace) in nested {
        existing.insert(name, AnnotationSymbol::Namespace(namespace));
    }
}

fn strip_parenthesized(mut expression: &Expression) -> &Expression {
    while let ExpressionKind::Parenthesized(inner) = &expression.kind {
        expression = inner;
    }
    expression
}

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ConstantValue {
    Number(f64),
    BigInt(i128),
    String(String),
    UnpairedString(Utf16String),
    Boolean(bool),
    Null,
    Undefined,
    Array(EvalArray<ConstantValue>),
    Enum {
        name: String,
        member: String,
    },
    Annotation {
        name: String,
        arguments: Vec<ConstantValue>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Utf16String(Vec<u16>);

impl Utf16String {
    pub(crate) fn units(&self) -> &[u16] {
        &self.0
    }

    pub(crate) fn push_string(&mut self, value: &Self) {
        self.0.extend_from_slice(value.units());
    }

    pub(crate) fn push_str(&mut self, value: &str) {
        self.0.extend(value.encode_utf16());
    }

    pub(crate) fn to_utf8(&self) -> Result<String, std::string::FromUtf16Error> {
        String::from_utf16(self.units())
    }
}

impl From<&str> for Utf16String {
    fn from(value: &str) -> Self {
        value.encode_utf16().collect()
    }
}

impl From<String> for Utf16String {
    fn from(value: String) -> Self {
        value.as_str().into()
    }
}

impl FromIterator<u16> for Utf16String {
    fn from_iter<T: IntoIterator<Item = u16>>(units: T) -> Self {
        Self(units.into_iter().collect())
    }
}

impl crate::evaluation::CastValue for ConstantValue {
    fn array(&self) -> Option<&EvalArray<Self>> {
        self.as_array()
    }
    fn category(&self) -> &'static str {
        self.category()
    }
    fn matches_literal(&self, literal: &TypeLiteral) -> bool {
        constant_matches_literal(self, literal)
    }
    fn matches_named(&self, name: &str) -> Option<bool> {
        match name {
            "Object" => Some(matches!(self, Self::Array(_) | Self::Annotation { .. })),
            "Number" | "String" | "Boolean" | "BigInt" | "Symbol" => Some(self.category() == name),
            _ => None,
        }
    }
}

impl ConstantValue {
    pub(crate) fn as_array(&self) -> Option<&EvalArray<Self>> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    pub(crate) fn from_utf16_string(value: Utf16String) -> Self {
        match value.to_utf8() {
            Ok(text) => Self::String(text),
            Err(_) => Self::UnpairedString(value),
        }
    }

    pub(crate) fn string_units(&self) -> Option<impl Iterator<Item = u16> + Clone + '_> {
        let (text, units): (&str, &[u16]) = match self {
            Self::String(text) => (text, &[]),
            Self::UnpairedString(value) => ("", value.units()),
            _ => return None,
        };
        Some(text.encode_utf16().chain(units.iter().copied()))
    }

    pub(crate) fn is_string(&self) -> bool {
        matches!(self, Self::String(_) | Self::UnpairedString(_))
    }

    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Number(_) => "Number",
            Self::BigInt(_) => "BigInt",
            Self::String(_) | Self::UnpairedString(_) => "String",
            Self::Boolean(_) => "Boolean",
            Self::Null => "null",
            Self::Undefined => "undefined",
            Self::Array(_) => "Array",
            Self::Enum { .. } => "constant enum",
            Self::Annotation { .. } => "nested annotation",
        }
    }
}

#[derive(Debug, Clone)]
struct EvaluatedConstant {
    span: Span,
    value: ConstantValue,
}

#[derive(Debug, Clone)]
pub(crate) struct ConstantEvaluationError {
    pub(crate) span: Span,
    pub(crate) message: String,
}

impl ConstantEvaluationError {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }

    pub(crate) fn new_with_code(
        span: Span,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            span,
            message: format!("[{code}] {}", message.into()),
        }
    }
}

pub(crate) struct AnnotationValidation {
    pub metadata: ModuleAnnotations,
    pub diagnostics: Vec<Diagnostic>,
    pub semantics: AnnotationSemantics,
}

pub(crate) fn validate(source_file: &SourceFile) -> AnnotationValidation {
    let semantics = AnnotationSemantics::from_source(source_file, None);
    validate_with_semantics(source_file, &semantics)
}

pub(crate) fn validate_with_semantics(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
) -> AnnotationValidation {
    validate_with_semantics_and_compile_time(source_file, semantics, None)
}

pub(crate) fn validate_with_semantics_and_compile_time(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> AnnotationValidation {
    let environment = TypeEnvironment::collect(&source_file.statements, semantics);
    let mut validator = AnnotationValidator {
        metadata: ModuleAnnotations::default(),
        semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: Vec::new(),
        evaluating_initializers: Vec::new(),
        compile_time,
    };
    validator.check_statements(&source_file.statements);
    AnnotationValidation {
        metadata: validator.metadata,
        diagnostics: validator.diagnostics,
        semantics: semantics.clone(),
    }
}

pub(crate) fn evaluate_module_initializer(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    context: crate::compile_time::Context<'_>,
    name: &str,
    initializer: &Expression,
    active: &[&Expression],
) -> Result<ConstantValue, ConstantEvaluationError> {
    let environment = TypeEnvironment::collect(statements, semantics);
    let mut validator = AnnotationValidator {
        metadata: ModuleAnnotations::default(),
        semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: vec![constant_scope_for_statements(statements)],
        evaluating_initializers: active.to_vec(),
        compile_time: Some(context),
    };
    validator.evaluate_constant_binding(name, initializer.span, 0, initializer)
}

/// Scalar module constants that can be linked without evaluating top-level
/// statements. References and mutable bindings remain opaque while folding.
pub(crate) fn link_time_scalar_constants(file: &SourceFile) -> HashSet<String> {
    let mut scope = constant_scope_for_statements(&file.statements);
    let mut initializers = Vec::new();
    for (name, binding) in &mut scope {
        if let ConstantBinding::Initializer(expr) = binding {
            initializers.push((expr.span.start, name.clone(), *expr));
            *binding = ConstantBinding::Runtime;
        }
    }
    initializers.sort_by_key(|(start, _, _)| *start);
    let semantics = AnnotationSemantics::from_source(file, None);
    let environment = TypeEnvironment::collect(&file.statements, &semantics);
    let mut evaluator = AnnotationValidator {
        semantics: &semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: vec![scope],
        evaluating_initializers: Vec::new(),
        compile_time: None,
        metadata: Default::default(),
    };
    let mut constants = HashSet::new();
    for (_, name, expr) in initializers {
        if let Ok(value) = evaluator.evaluate_constant(expr) {
            if !matches!(
                value,
                ConstantValue::Array(_) | ConstantValue::Annotation { .. }
            ) {
                constants.insert(name.clone());
                evaluator.constant_scopes[0].insert(name, ConstantBinding::Value(value));
            }
        }
    }
    constants
}

pub(crate) fn conditional_macro_argument_diagnostics(
    annotation: &Annotation,
    builtin: BuiltinMacro,
    semantics: &AnnotationSemantics,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let name = builtin.display_name();
    if annotation.arguments.is_empty() {
        diagnostics.push(Diagnostic::error(
            annotation.span,
            format!("`@{name}` requires at least one target value"),
        ));
        return diagnostics;
    }

    let (std_enum, allowed) = match builtin {
        BuiltinMacro::Evaluation => (StdEnum::EvaluationTarget, &["CompileTime", "Runtime"][..]),
        BuiltinMacro::Platform => (
            StdEnum::PlatformTarget,
            &[
                "Windows",
                "MacOS",
                "Linux",
                "Android",
                "IOS",
                "HarmonyOS",
                "OpenHarmony",
                "FreeBSD",
            ][..],
        ),
        BuiltinMacro::Architecture => (
            StdEnum::ArchitectureTarget,
            &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"][..],
        ),
        BuiltinMacro::Transparent => return diagnostics,
    };
    let enum_name = std_enum.display_name();

    for argument in &annotation.arguments {
        let expression = match argument {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                diagnostics.push(Diagnostic::error(
                    type_node.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                ));
                continue;
            }
            AnnotationArgument::Spread(spread) => {
                diagnostics.push(Diagnostic::error(
                    spread.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                ));
                continue;
            }
        };
        let valid = semantics
            .std_enum_member(expression, std_enum)
            .is_some_and(|member| allowed.contains(&member));
        if !valid {
            diagnostics.push(Diagnostic::error(
                expression.span,
                format!("`@{name}` arguments must be `{enum_name}` enum values"),
            ));
        }
    }
    diagnostics
}

pub(crate) fn collect_local_annotation_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_names_from_statement(statement, &mut names);
    }
    names
}

fn collect_local_names_from_statement(statement: &Statement, names: &mut HashSet<String>) {
    match &statement.kind {
        StatementKind::Annotation(annotation) => {
            names.insert(annotation.name.name.clone());
        }
        StatementKind::Macro(macro_declaration) => {
            names.insert(macro_declaration.name.name.clone());
        }
        _ => {}
    }
    for child in statement_child_statements(statement) {
        collect_local_names_from_statement(child, names);
    }
}

#[derive(Debug, Default)]
struct TypeEnvironment {
    cast_types: crate::evaluation::CastBindings,
    annotations: HashSet<String>,
    enums: HashMap<String, EnumInfo>,
    classes: HashSet<String>,
    interfaces: HashMap<String, InterfaceInfo>,
    transparent_interfaces: Vec<InterfaceDeclaration>,
    aliases: HashMap<String, AliasInfo>,
    imports: HashMap<String, ImportedType>,
    ast_namespaces: HashSet<String>,
    namespaces: HashSet<String>,
    runtime_values: HashSet<String>,
}

#[derive(Debug, Clone)]
struct EnumInfo {
    constant: bool,
}

#[derive(Debug, Clone)]
struct InterfaceInfo {
    transparent: bool,
    type_parameters: Vec<TypeParameter>,
    extends: Vec<TypeNode>,
}

#[derive(Debug, Clone)]
struct AliasInfo {
    type_parameters: Vec<TypeParameter>,
    target: TypeNode,
}

#[derive(Debug, Clone)]
struct ImportedType {
    canonical: String,
    module: String,
}

impl TypeEnvironment {
    fn collect(statements: &[Statement], semantics: &AnnotationSemantics) -> Self {
        let mut environment = Self {
            cast_types: crate::evaluation::CastBindings::from_statements(statements),
            ..Self::default()
        };
        for statement in statements {
            environment.collect_statement(statement, semantics);
        }
        environment
    }

    fn collect_statement(&mut self, statement: &Statement, semantics: &AnnotationSemantics) {
        match &statement.kind {
            StatementKind::Import(import) => self.collect_import(import),
            StatementKind::Annotation(annotation) => {
                self.annotations.insert(annotation.name.name.clone());
            }
            StatementKind::Enum(enum_declaration) => {
                let constant = enum_declaration
                    .members
                    .iter()
                    .all(|member| member.fields.is_none());
                self.enums
                    .insert(enum_declaration.name.name.clone(), EnumInfo { constant });
            }
            StatementKind::Class(class) => {
                self.classes.insert(class.name.name.clone());
                self.runtime_values.insert(class.name.name.clone());
            }
            StatementKind::Interface(interface) => {
                let transparent = interface.annotations.iter().any(|annotation| {
                    semantics.is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
                });
                if transparent {
                    self.transparent_interfaces.push(interface.clone());
                }
                self.interfaces.insert(
                    interface.name.name.clone(),
                    InterfaceInfo {
                        transparent,
                        type_parameters: interface.type_parameters.clone(),
                        extends: interface.extends.clone(),
                    },
                );
            }
            StatementKind::TypeAlias(type_alias) => {
                self.aliases.insert(
                    type_alias.name.name.clone(),
                    AliasInfo {
                        type_parameters: type_alias.type_parameters.clone(),
                        target: type_alias.type_node.clone(),
                    },
                );
            }
            StatementKind::Namespace(namespace) => {
                if let Some(first) = namespace.name.segments.first() {
                    self.namespaces.insert(first.name.clone());
                }
            }
            StatementKind::Function(function) => {
                self.runtime_values.insert(function.name.name.clone());
            }
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    collect_binding_names(&declaration.pattern, &mut self.runtime_values);
                }
            }
            _ => {}
        }

        for child in statement_child_statements(statement) {
            self.collect_statement(child, semantics);
        }
    }

    fn collect_import(&mut self, import: &ImportDeclaration) {
        let module = import.source.value.as_str();
        if let Some(namespace) = &import.namespace_import {
            if module == "std/ast" {
                self.ast_namespaces.insert(namespace.name.clone());
            }
            self.imports.insert(
                namespace.name.clone(),
                ImportedType {
                    canonical: "*".to_owned(),
                    module: module.to_owned(),
                },
            );
        }
        for specifier in &import.named_imports {
            let Some(imported) = specifier.imported.as_identifier() else {
                continue;
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.imports.insert(
                local.name.clone(),
                ImportedType {
                    canonical: imported.name.clone(),
                    module: module.to_owned(),
                },
            );
        }
    }

    fn has_local_declaration(&self, name: &str) -> bool {
        self.annotations.contains(name)
            || self.enums.contains_key(name)
            || self.classes.contains(name)
            || self.interfaces.contains_key(name)
            || self.aliases.contains_key(name)
            || self.namespaces.contains(name)
            || self.runtime_values.contains(name)
    }
}

pub(crate) fn collect_binding_names(pattern: &BindingPattern, names: &mut HashSet<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            names.insert(identifier.name.clone());
        }
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_names(pattern, names);
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        collect_binding_names(&rest.pattern, names);
                    }
                }
            }
        }
    }
}

pub(crate) fn annotation_rule_from_declaration(
    annotation: &AnnotationDeclaration,
    statements: &[Statement],
    imports: Option<&LinkedImportEnvironment>,
) -> UserAnnotationRule {
    let mut import_semantics = AnnotationSemantics::default();
    import_semantics.collect_constant_imports(statements, imports);
    import_semantics.collect_import_bindings(statements, imports);
    let local_names = collect_local_annotation_names(statements);
    let mut targets = None;
    let mut retention = AnnotationRetention::Source;
    let mut inherited = false;
    let mut repeatable = false;
    let mut default_values = Vec::new();
    for meta in &annotation.annotations {
        let Some(first) = meta.name.segments.first() else {
            continue;
        };
        if local_names.contains(&first.name) {
            continue;
        }
        let AnnotationSymbol::MetaAnnotation(kind) =
            import_semantics.resolve_annotation(&meta.name)
        else {
            continue;
        };
        match kind {
            MetaAnnotation::Target => {
                let mut union = HashSet::new();
                let mut valid = !meta.arguments.is_empty();
                for argument in &meta.arguments {
                    let AnnotationArgument::Expression(expression) = argument else {
                        valid = false;
                        continue;
                    };
                    let Some(target_name) =
                        import_semantics.std_enum_member(expression, StdEnum::AnnotationTarget)
                    else {
                        valid = false;
                        continue;
                    };
                    let Some(target) = AnnotationTarget::from_name(target_name) else {
                        valid = false;
                        continue;
                    };
                    union.insert(target);
                }
                if valid {
                    targets.get_or_insert_with(HashSet::new).extend(union);
                }
            }
            MetaAnnotation::Repeatable => repeatable = true,
            MetaAnnotation::Inherited => inherited = true,
            MetaAnnotation::Retention => {
                if let [AnnotationArgument::Expression(expression)] = meta.arguments.as_slice() {
                    if let Some(policy) = import_semantics
                        .std_enum_member(expression, StdEnum::RetentionPolicy)
                        .and_then(AnnotationRetention::from_name)
                    {
                        retention = policy;
                    }
                }
            }
        }
    }

    if let Some(constructor) = &annotation.constructor {
        let environment = TypeEnvironment::collect(statements, &import_semantics);
        let mut validator = AnnotationValidator {
            metadata: ModuleAnnotations::default(),
            semantics: &import_semantics,
            environment: &environment,
            diagnostics: Vec::new(),
            constant_scopes: vec![constant_scope_for_statements(statements)],
            evaluating_initializers: Vec::new(),
            compile_time: None,
        };
        for parameter in &constructor.parameters {
            default_values.push(parameter.default_value.as_ref().map(|expression| {
                match validator.evaluate_constant(expression) {
                    Ok(value) => AnnotationDefault::Value(value),
                    // Project helpers and imported constants require the linked definition module.
                    Err(_) => AnnotationDefault::Deferred(std::sync::Arc::new(expression.clone())),
                }
            }));
        }
    }

    UserAnnotationRule {
        identity: format!(
            "local:{}@{}",
            annotation.name.name, annotation.name.span.start
        ),
        targets,
        retention,
        inherited,
        repeatable,
        required_parameters: annotation.constructor.as_ref().map_or(0, |constructor| {
            constructor
                .parameters
                .iter()
                .filter(|parameter| {
                    !parameter.optional && !parameter.is_rest && parameter.default_value.is_none()
                })
                .count()
        }),
        maximum_parameters: match &annotation.constructor {
            Some(constructor)
                if constructor
                    .parameters
                    .iter()
                    .any(|parameter| parameter.is_rest) =>
            {
                None
            }
            Some(constructor) => Some(constructor.parameters.len()),
            None => Some(0),
        },
        parameters: annotation
            .constructor
            .as_ref()
            .map(|constructor| {
                constructor
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(index, parameter)| AnnotationParameterRule {
                        type_node: parameter.type_node.clone(),
                        default_value: default_values.get(index).cloned().flatten(),
                        is_optional: parameter.optional,
                        is_rest: parameter.is_rest,
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

enum ConstantBinding<'a> {
    Initializer(&'a Expression),
    Value(ConstantValue),
    Enum(&'a EnumDeclaration),
    Class(Span),
    Runtime,
}

type ConstantScope<'a> = HashMap<String, ConstantBinding<'a>>;

fn constant_scope_for_statements(statements: &[Statement]) -> ConstantScope<'_> {
    let mut scope = ConstantScope::new();
    for statement in statements {
        collect_constant_bindings(statement, &mut scope);
    }
    scope
}

pub(crate) fn declared_value_bindings(statements: &[Statement]) -> HashSet<String> {
    constant_scope_for_statements(statements)
        .into_keys()
        .collect()
}

fn collect_constant_bindings<'a>(statement: &'a Statement, scope: &mut ConstantScope<'a>) {
    let runtime_name = match &statement.kind {
        StatementKind::Export(export) => {
            if let ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) =
                &export.kind
            {
                collect_constant_bindings(inner, scope);
            }
            return;
        }
        StatementKind::Variable(variable) => {
            collect_variable_bindings(variable, scope);
            return;
        }
        StatementKind::Enum(declaration) => {
            scope.insert(
                declaration.name.name.clone(),
                ConstantBinding::Enum(declaration),
            );
            return;
        }
        StatementKind::Using(using) => {
            scope.extend(
                using
                    .declarations
                    .iter()
                    .map(|declaration| (declaration.name.name.clone(), ConstantBinding::Runtime)),
            );
            return;
        }
        StatementKind::Class(class) => {
            scope.insert(
                class.name.name.clone(),
                ConstantBinding::Class(class.name.span),
            );
            return;
        }
        StatementKind::Function(function) => Some(&function.name),
        StatementKind::Namespace(namespace) => namespace.name.segments.first(),
        StatementKind::Annotation(annotation) => Some(&annotation.name),
        StatementKind::Macro(macro_declaration) => Some(&macro_declaration.name),
        _ => None,
    };
    if let Some(name) = runtime_name {
        scope.insert(name.name.clone(), ConstantBinding::Runtime);
    }
}

fn collect_variable_bindings<'a>(variable: &'a VariableStatement, scope: &mut ConstantScope<'a>) {
    for declaration in &variable.declarations {
        if variable.kind == VariableKind::Const {
            if let (Some(name), Some(initializer)) = (
                declaration.pattern.as_identifier(),
                &declaration.initializer,
            ) {
                scope.insert(name.name.clone(), ConstantBinding::Initializer(initializer));
                continue;
            }
        }
        collect_runtime_bindings(&declaration.pattern, scope);
    }
}

fn collect_runtime_bindings(pattern: &BindingPattern, scope: &mut ConstantScope<'_>) {
    let mut names = HashSet::new();
    collect_binding_names(pattern, &mut names);
    scope.extend(
        names
            .into_iter()
            .map(|name| (name, ConstantBinding::Runtime)),
    );
}

fn collect_runtime_pattern_bindings(pattern: &Pattern, scope: &mut ConstantScope<'_>) {
    match &pattern.kind {
        PatternKind::Binding(name)
        | PatternKind::Type {
            binding: Some(name),
            ..
        } => {
            scope.insert(name.name.clone(), ConstantBinding::Runtime);
        }
        PatternKind::Or(patterns)
        | PatternKind::Enum {
            payload: Some(patterns),
            ..
        }
        | PatternKind::Array(ArrayPattern {
            elements: patterns, ..
        }) => {
            for pattern in patterns {
                collect_runtime_pattern_bindings(pattern, scope);
            }
        }
        PatternKind::Rest(inner) => collect_runtime_pattern_bindings(inner, scope),
        _ => {}
    }
}

struct AnnotationValidator<'a> {
    metadata: ModuleAnnotations,
    semantics: &'a AnnotationSemantics,
    environment: &'a TypeEnvironment,
    diagnostics: Vec<Diagnostic>,
    constant_scopes: Vec<ConstantScope<'a>>,
    evaluating_initializers: Vec<&'a Expression>,
    compile_time: Option<crate::compile_time::Context<'a>>,
}

impl<'a> AnnotationValidator<'a> {
    fn declaration_scope(&self) -> Option<DeclarationScope<'_>> {
        self.semantics
            .quote_project
            .as_ref()
            .map(|project| DeclarationScope {
                project,
                path: &self.semantics.module_path,
            })
            .or_else(|| {
                self.compile_time
                    .as_ref()
                    .map(crate::compile_time::Context::declaration_scope)
            })
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn error_with_code(&mut self, span: Span, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    fn with_constant_scope<T>(
        &mut self,
        scope: ConstantScope<'a>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.constant_scopes.push(scope);
        let result = run(self);
        self.constant_scopes.pop();
        result
    }

    fn check_statements(&mut self, statements: &'a [Statement]) {
        self.with_constant_scope(constant_scope_for_statements(statements), |validator| {
            for statement in statements {
                validator.check_statement(statement);
            }
        });
    }

    fn check_body(&mut self, parameters: &[Parameter], body: &'a BlockStatement) {
        let mut scope = ConstantScope::new();
        for parameter in parameters {
            collect_runtime_bindings(&parameter.pattern, &mut scope);
        }
        self.with_constant_scope(scope, |validator| {
            validator.check_statements(&body.statements)
        });
    }

    fn check_statement(&mut self, statement: &'a Statement) {
        match &statement.kind {
            StatementKind::Import(import) => {
                self.check_import_annotations(&import.annotations);
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.check_statement(inner);
                }
                ExportKind::DefaultExpression(expression) => self.check_expression(expression),
                _ => {}
            },
            StatementKind::Function(function) => {
                self.check_annotations(
                    Some(AnnotationTarget::FunctionDeclaration),
                    function.span,
                    &function.annotations,
                );
                self.check_parameters(
                    &function.parameters,
                    Some(AnnotationTarget::FunctionParameterDeclaration),
                );
                self.check_body(&function.parameters, &function.body);
            }
            StatementKind::Class(class) => {
                self.record_class_parent(class);
                self.check_annotations(
                    Some(AnnotationTarget::ClassDeclaration),
                    class.name.span,
                    &class.annotations,
                );
                self.check_class_members(&class.members);
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
            }
            StatementKind::Enum(enum_declaration) => {
                self.check_annotations(
                    Some(AnnotationTarget::EnumDeclaration),
                    enum_declaration.span,
                    &enum_declaration.annotations,
                );
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.check_annotations(
                    Some(AnnotationTarget::InterfaceDeclaration),
                    interface.span,
                    &interface.annotations,
                );
                self.check_interface_members(&interface.members);
            }
            StatementKind::TypeAlias(type_alias) => {
                self.check_annotations(None, type_alias.span, &type_alias.annotations);
            }
            StatementKind::Namespace(namespace) => {
                self.check_annotations(None, namespace.span, &namespace.annotations);
                self.check_statements(&namespace.body);
            }
            StatementKind::Annotation(annotation) => {
                self.check_annotation_declaration(annotation);
            }
            StatementKind::Macro(macro_declaration) => {
                self.check_macro_declaration(macro_declaration);
                self.check_body(&macro_declaration.parameters, &macro_declaration.body);
            }
            StatementKind::DeclareGlobal(global) => self.check_statements(&global.body),
            StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.check_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.check_expression(&if_statement.condition);
                self.check_statements(std::slice::from_ref(&*if_statement.then_branch));
                if let Some(branch) = &if_statement.else_branch {
                    self.check_statements(std::slice::from_ref(&**branch));
                }
            }
            StatementKind::While(while_statement) => {
                self.check_expression(&while_statement.condition);
                self.check_statements(std::slice::from_ref(&*while_statement.body));
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.check_statements(std::slice::from_ref(&*do_while_statement.body));
                self.check_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                let mut scope = ConstantScope::new();
                if let Some(ForInitializer::Variable(variable)) = &for_statement.initializer {
                    collect_variable_bindings(variable, &mut scope);
                }
                self.with_constant_scope(scope, |validator| {
                    if let Some(initializer) = &for_statement.initializer {
                        match initializer {
                            ForInitializer::Variable(variable) => {
                                for declaration in &variable.declarations {
                                    if let Some(initializer) = &declaration.initializer {
                                        validator.check_expression(initializer);
                                    }
                                }
                            }
                            ForInitializer::Expression(expression) => {
                                validator.check_expression(expression);
                            }
                        }
                    }
                    if let Some(condition) = &for_statement.condition {
                        validator.check_expression(condition);
                    }
                    if let Some(update) = &for_statement.update {
                        validator.check_expression(update);
                    }
                    validator.check_statements(std::slice::from_ref(&*for_statement.body));
                });
            }
            StatementKind::ForIn(for_in_statement) => {
                self.check_for_each(
                    &for_in_statement.binding,
                    &for_in_statement.expression,
                    &for_in_statement.body,
                );
            }
            StatementKind::ForOf(for_of_statement) => {
                self.check_for_each(
                    &for_of_statement.binding,
                    &for_of_statement.expression,
                    &for_of_statement.body,
                );
            }
            StatementKind::Try(try_statement) => {
                self.check_statements(&try_statement.body.statements);
                for clause in &try_statement.catch_clauses {
                    let mut scope = ConstantScope::new();
                    if let Some(parameter) = &clause.parameter {
                        scope.insert(parameter.name.name.clone(), ConstantBinding::Runtime);
                        if let Some(pattern) = &parameter.pattern {
                            collect_runtime_pattern_bindings(pattern, &mut scope);
                        }
                    }
                    self.with_constant_scope(scope, |validator| {
                        if let Some(guard) =
                            clause.parameter.as_ref().and_then(|p| p.guard.as_ref())
                        {
                            validator.check_expression(guard);
                        }
                        validator.check_statements(&clause.body.statements);
                    });
                }
                if let Some(body) = &try_statement.finally_body {
                    self.check_statements(&body.statements);
                }
            }
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.check_expression(&declaration.initializer);
                }
            }
            StatementKind::Block(block) => self.check_statements(&block.statements),
            StatementKind::Expression(expression_statement) => {
                self.check_expression(&expression_statement.expression);
            }
        }
    }

    fn check_for_each(
        &mut self,
        binding: &'a ForEachBinding,
        expression: &'a Expression,
        body: &'a Statement,
    ) {
        self.check_expression(expression);
        let mut scope = ConstantScope::new();
        match binding {
            ForEachBinding::Variable(variable) => {
                for declaration in &variable.declarations {
                    collect_runtime_bindings(&declaration.pattern, &mut scope);
                    if let Some(initializer) = &declaration.initializer {
                        self.check_expression(initializer);
                    }
                }
            }
            ForEachBinding::Expression(expression) => self.check_expression(expression),
        }
        self.with_constant_scope(scope, |validator| {
            validator.check_statements(std::slice::from_ref(body));
        });
    }

    fn check_expression(&mut self, expression: &'a Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.check_expression(expression),
                        ArrayElement::Spread(spread) => self.check_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner)
            | ExpressionKind::Unary { operand: inner, .. }
            | ExpressionKind::Update { operand: inner, .. }
            | ExpressionKind::Await(inner) => self.check_expression(inner),
            ExpressionKind::Binary { left, right, .. } => {
                self.check_expression(left);
                self.check_expression(right);
            }
            ExpressionKind::InstanceOf { value, .. } => self.check_expression(value),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.check_expression(condition);
                self.check_expression(when_true);
                self.check_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.check_expression(target);
                self.check_expression(value);
            }
            ExpressionKind::Call {
                callee,
                arguments,
                trailing_closure,
                ..
            }
            | ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                ..
            } => {
                self.check_expression(callee);
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => self.check_expression(expression),
                        CallArgument::Spread(spread) => self.check_expression(&spread.argument),
                    }
                }
                if let Some(closure) = trailing_closure {
                    self.check_arrow_function(closure);
                }
            }
            ExpressionKind::Member { object, .. } => self.check_expression(object),
            ExpressionKind::Index { object, index, .. } => {
                self.check_expression(object);
                self.check_expression(index);
            }
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.check_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.check_arrow_function(arrow),
            ExpressionKind::Function(function) => {
                self.check_parameters(&function.parameters, None);
                self.check_body(&function.parameters, &function.body);
            }
            ExpressionKind::Class(class) => {
                if let Some(ClassHeritage::Expression(expression)) = &class.extends {
                    self.check_expression(expression);
                }
                self.check_class_members(&class.members);
            }
            ExpressionKind::Import(import) => self.check_expression(&import.argument),
            ExpressionKind::As {
                expression: inner, ..
            } => self.check_expression(inner),
            ExpressionKind::Match(match_expression) => {
                self.check_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    let mut scope = ConstantScope::new();
                    collect_runtime_pattern_bindings(&arm.pattern, &mut scope);
                    self.with_constant_scope(scope, |validator| {
                        if let Some(guard) = &arm.guard {
                            validator.check_expression(guard);
                        }
                        match &arm.body {
                            MatchArmBody::Expression(expression) => {
                                validator.check_expression(expression)
                            }
                            MatchArmBody::Block(block) => {
                                validator.check_statements(&block.statements)
                            }
                        }
                    });
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.check_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.check_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    match argument {
                        AnnotationArgument::Expression(expression) => {
                            self.check_expression(expression)
                        }
                        AnnotationArgument::Spread(spread) => {
                            self.check_expression(&spread.argument)
                        }
                        AnnotationArgument::Type(_) => {}
                    }
                }
                self.check_nested_annotation(annotation);
            }
        }
    }

    fn check_nested_annotation(&mut self, annotation: &'a Annotation) {
        let name = annotation_name(annotation);
        match self.semantics.resolve_annotation(&annotation.name) {
            AnnotationSymbol::UserAnnotation(rule) => {
                self.validate_annotation_call(annotation, &rule);
            }
            AnnotationSymbol::Diagnostic | AnnotationSymbol::External => {}
            AnnotationSymbol::Unknown => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    annotation.span,
                    "unknown-annotation",
                    format!("unknown nested annotation `@{name}`"),
                ));
            }
            AnnotationSymbol::Macro
            | AnnotationSymbol::BuiltinMacro(_)
            | AnnotationSymbol::StdEnum(_)
            | AnnotationSymbol::MetaAnnotation(_)
            | AnnotationSymbol::Namespace(_) => {
                self.error(
                    annotation.span,
                    format!("`@{name}` is not valid as a nested annotation value"),
                );
            }
        }
    }

    fn check_arrow_function(&mut self, arrow: &'a ArrowFunctionExpression) {
        self.check_parameters(&arrow.parameters, None);
        let mut scope = ConstantScope::new();
        for parameter in &arrow.parameters {
            collect_runtime_bindings(&parameter.pattern, &mut scope);
        }
        self.with_constant_scope(scope, |validator| match &arrow.body {
            ArrowFunctionBody::Expression(expression) => validator.check_expression(expression),
            ArrowFunctionBody::Block(block) => validator.check_statements(&block.statements),
        });
    }

    fn record_class_parent(&mut self, class: &ClassDeclaration) {
        let Some(scope) = self.declaration_scope() else {
            return;
        };
        let names = match &class.extends {
            Some(ClassHeritage::Type(ty)) => match &ty.kind {
                TypeNodeKind::Named { name, .. } => vec![name.clone()],
                TypeNodeKind::Qualified { name, .. } => name.segments.clone(),
                _ => return,
            },
            Some(ClassHeritage::Expression(expr)) => match nominal::member_path(expr) {
                Some(names) => names,
                None => return,
            },
            None => return,
        };
        let local = if let [name] = names.as_slice() {
            match self.identifier_constant_binding(name) {
                Some((_, ConstantBinding::Class(span))) => Some(AnnotationSite {
                    path: scope.path.to_owned(),
                    span: *span,
                }),
                Some(_) => return,
                None => None,
            }
        } else {
            None
        };
        let base = local.or_else(|| {
            let LinkedType::Class {
                canonical,
                declaration,
            } = scope.lookup(&names, class.name.span, false)?
            else {
                return None;
            };
            Some(AnnotationSite {
                path: scope.for_identity(&canonical).path.to_owned(),
                span: declaration.name.span,
            })
        });
        if let Some(base) = base {
            let subject = AnnotationSite {
                path: scope.path.to_owned(),
                span: class.name.span,
            };
            self.metadata.parents.push((subject, base));
        }
    }

    fn check_class_members(&mut self, members: &'a [ClassMember]) {
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassFieldDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    if let Some(initializer) = &field.initializer {
                        self.check_expression(initializer);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassMethodDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::ClassMethodParameterDeclaration),
                    );
                    self.check_body(&method.parameters, &method.body);
                }
                ClassMemberKind::Getter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassGetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                    if let Some(body) = &accessor.body {
                        self.check_body(&accessor.parameters, body);
                    }
                }
                ClassMemberKind::Setter(accessor) => {
                    self.check_annotations(
                        Some(AnnotationTarget::ClassSetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&accessor.parameters, None);
                    if let Some(body) = &accessor.body {
                        self.check_body(&accessor.parameters, body);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_parameters(&constructor.parameters, None);
                    self.check_body(&constructor.parameters, &constructor.body);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_statements(&block.body.statements);
                }
                ClassMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, member.span, &member.annotations);
                }
            }
        }
    }

    fn check_interface_members(&mut self, members: &'a [InterfaceMember]) {
        for member in members {
            match &member.kind {
                InterfaceMemberKind::Field(_) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceFieldDeclaration),
                        member.span,
                        &member.annotations,
                    );
                }
                InterfaceMemberKind::Method(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceMethodDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(
                        &method.parameters,
                        Some(AnnotationTarget::InterfaceMethodParameterDeclaration),
                    );
                }
                InterfaceMemberKind::Getter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceGetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::Setter(method) => {
                    self.check_annotations(
                        Some(AnnotationTarget::InterfaceSetterDeclaration),
                        member.span,
                        &member.annotations,
                    );
                    self.check_parameters(&method.parameters, None);
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.check_annotations(None, member.span, &member.annotations);
                    self.check_parameters(&signature.parameters, None);
                }
                InterfaceMemberKind::Return(_) => {
                    self.check_annotations(None, member.span, &member.annotations);
                }
                InterfaceMemberKind::TypeAlias(type_alias) => {
                    self.check_annotations(None, type_alias.span, &type_alias.annotations);
                }
                InterfaceMemberKind::IndexSignature(_) => {
                    self.check_annotations(None, member.span, &member.annotations);
                }
            }
            if let InterfaceMemberKind::Method(method)
            | InterfaceMemberKind::Getter(method)
            | InterfaceMemberKind::Setter(method) = &member.kind
            {
                if let Some(body) = &method.body {
                    self.check_body(&method.parameters, body);
                }
            }
        }
    }

    fn check_parameters(&mut self, parameters: &'a [Parameter], target: Option<AnnotationTarget>) {
        for parameter in parameters {
            self.check_annotations(target, parameter.span, &parameter.annotations);
            if let Some(default_value) = &parameter.default_value {
                self.check_expression(default_value);
            }
        }
    }

    fn check_annotation_declaration(&mut self, declaration: &'a AnnotationDeclaration) {
        let mut seen = HashSet::new();
        for annotation in &declaration.annotations {
            let name = annotation_name(annotation);
            let AnnotationSymbol::MetaAnnotation(kind) =
                self.semantics.resolve_annotation(&annotation.name)
            else {
                self.error(
                    annotation.span,
                    format!(
                        "`@{name}` must refer to a built-in meta-annotation imported from `std`"
                    ),
                );
                continue;
            };
            if kind != MetaAnnotation::Target && !seen.insert(kind) {
                self.error(
                    annotation.span,
                    format!("built-in meta-annotation `@{name}` is not repeatable"),
                );
            }
            match kind {
                MetaAnnotation::Target => self.validate_target_meta_arguments(annotation),
                MetaAnnotation::Retention => self.validate_retention_meta_arguments(annotation),
                MetaAnnotation::Repeatable | MetaAnnotation::Inherited
                    if !annotation.arguments.is_empty() =>
                {
                    self.error(
                        annotation.span,
                        format!("`@{name}` does not accept arguments"),
                    );
                }
                _ => {}
            }
        }
        if let Some(constructor) = &declaration.constructor {
            if !constructor.body.statements.is_empty() {
                self.error_with_code(
                    constructor.body.span,
                    ANNOTATION_CONSTRUCTOR_CODE,
                    "annotation constructors must have an empty body",
                );
            }
            for (index, parameter) in constructor.parameters.iter().enumerate() {
                if parameter.is_rest && index + 1 != constructor.parameters.len() {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "rest parameters must be the last annotation constructor parameter",
                    );
                }
                let later_required = constructor.parameters[index + 1..]
                    .iter()
                    .take_while(|later| !later.is_rest)
                    .any(|later| !later.optional && later.default_value.is_none());
                if later_required && (parameter.optional || parameter.default_value.is_some()) {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "required annotation constructor parameters must precede optional and default parameters",
                    );
                }
                if !parameter
                    .modifiers
                    .iter()
                    .all(|modifier| annotation_parameter_modifier_is_allowed(*modifier))
                {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_CONSTRUCTOR_CODE,
                        "annotation constructor parameters only allow parameter-property modifiers",
                    );
                }
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameters must declare an explicit compile-time type",
                    );
                    continue;
                };
                if !self.annotation_parameter_type_is_allowed(
                    type_node,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        type_node.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        "annotation constructor parameter types must be Number, String, Boolean, BigInt, null, undefined, a literal, a constant enum, a transparent type, an array, a tuple, or a nested annotation",
                    );
                }
                if let Some(default_value) = &parameter.default_value {
                    self.validate_annotation_default(default_value, type_node);
                }
            }
            self.check_parameters(&constructor.parameters, None);
        }
    }

    fn check_macro_declaration(&mut self, declaration: &'a MacroDeclaration) {
        self.check_macro_annotations(&declaration.annotations);
        self.check_parameters(&declaration.parameters, None);

        let constraints: HashMap<String, Option<TypeNode>> = declaration
            .type_parameters
            .iter()
            .map(|parameter| (parameter.name.name.clone(), parameter.constraint.clone()))
            .collect();

        match declaration.parameters.first() {
            None => {
                self.error_with_code(
                    declaration.name.span,
                    MACRO_TARGET_TYPE_CODE,
                    "macro declarations require a first parameter whose type is a std/ast AST node",
                );
            }
            Some(parameter) => {
                let Some(type_node) = &parameter.type_node else {
                    self.error_with_code(
                        parameter.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must declare an AST node type",
                    );
                    self.validate_macro_return_type(declaration, &constraints);
                    return;
                };
                if !self.macro_target_type_is_valid(
                    type_node,
                    &constraints,
                    &HashMap::new(),
                    &mut HashSet::new(),
                ) {
                    self.error_with_code(
                        type_node.span,
                        MACRO_TARGET_TYPE_CODE,
                        "the first macro parameter must be a std/ast AST node type such as ClassDeclaration, ImportDeclaration, or TypeNode",
                    );
                }
            }
        }

        self.validate_macro_return_type(declaration, &constraints);
    }

    fn validate_macro_return_type(
        &mut self,
        declaration: &'a MacroDeclaration,
        constraints: &HashMap<String, Option<TypeNode>>,
    ) {
        let Some(return_type) = &declaration.return_type else {
            self.error_with_code(
                declaration.span,
                MACRO_RETURN_TYPE_CODE,
                "macro declarations must declare an AST node, AST node sequence, or void return type",
            );
            return;
        };
        if !self.macro_return_type_is_valid(
            return_type,
            constraints,
            &HashMap::new(),
            &mut HashSet::new(),
        ) {
            self.error_with_code(
                return_type.span,
                MACRO_RETURN_TYPE_CODE,
                "macro return types must be an AST node, an AST node sequence, or void",
            );
        }
    }

    fn annotation_parameter_type_is_allowed(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        if let Some(ty) = self
            .declaration_scope()
            .and_then(|scope| scope.nominal_type(type_node))
        {
            match ty {
                LinkedType::Annotation { .. } => return true,
                LinkedType::Enum { declaration, .. } => {
                    return declaration
                        .members
                        .iter()
                        .all(|member| member.fields.is_none())
                }
                _ => {}
            }
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("annotation-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let allowed =
                        self.annotation_parameter_type_is_allowed(substituted, substitutions, seen);
                    seen.remove(&key);
                    return allowed;
                }
                if self.environment.annotations.contains(&name.name) {
                    return true;
                }
                if let Some(enum_info) = self.environment.enums.get(&name.name) {
                    return enum_info.constant;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("annotation-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let allowed =
                        self.annotation_parameter_type_is_allowed(&alias.target, &merged, seen);
                    seen.remove(&key);
                    return allowed;
                }
                if self.environment.classes.contains(&name.name) {
                    return false;
                }
                if let Some(interface) = self.environment.interfaces.get(&name.name) {
                    return self.annotation_transparent_interface_is_allowed(
                        interface,
                        arguments,
                        substitutions,
                        seen,
                    );
                }

                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if imported.is_some_and(|imported| imported.module == "std/ast") {
                    return false;
                }
                if is_allowed_annotation_primitive(canonical) {
                    return arguments.is_empty();
                }
                if is_array_type_name(canonical) {
                    return arguments.len() == 1
                        && self.annotation_parameter_type_is_allowed(
                            &arguments[0],
                            substitutions,
                            seen,
                        );
                }
                if is_builtin_constant_enum(canonical) {
                    return true;
                }
                if self.annotation_type_name_is_known_invalid(canonical) {
                    return false;
                }
                if imported.is_some_and(|imported| imported.module.starts_with("std")) {
                    return false;
                }
                false
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(last) = name.segments.last() else {
                    return false;
                };
                let Some(first) = name.segments.first() else {
                    return false;
                };
                if self.environment.ast_namespaces.contains(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return false;
                }
                if is_allowed_annotation_primitive(&last.name) {
                    return arguments.is_empty();
                }
                if is_array_type_name(&last.name) {
                    return arguments.len() == 1
                        && self.annotation_parameter_type_is_allowed(
                            &arguments[0],
                            substitutions,
                            seen,
                        );
                }
                if is_builtin_constant_enum(&last.name) {
                    return true;
                }
                if self.annotation_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                false
            }
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.annotation_parameter_type_is_allowed(inner, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => elements.iter().all(|element| {
                self.annotation_parameter_type_is_allowed(element, substitutions, seen)
            }),
            TypeNodeKind::NamedTupleElement { type_node, .. } => {
                self.annotation_parameter_type_is_allowed(type_node, substitutions, seen)
            }
            TypeNodeKind::Literal(_) => true,
            _ => false,
        }
    }

    fn annotation_transparent_interface_is_allowed(
        &self,
        interface: &InterfaceInfo,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        if !interface.transparent {
            return false;
        }
        if interface.extends.is_empty() {
            return true;
        }
        let key = format!("annotation-transparent:{:?}", interface.type_parameters);
        if !seen.insert(key.clone()) {
            return true;
        }
        let merged = self.merge_type_parameter_substitutions(
            &interface.type_parameters,
            arguments,
            substitutions,
        );
        let allowed = interface
            .extends
            .iter()
            .all(|extended| self.annotation_parameter_type_is_allowed(extended, &merged, seen));
        seen.remove(&key);
        allowed
    }

    fn macro_target_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_target_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_target_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid =
                        self.macro_target_type_is_valid(&alias.target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(&name.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Parenthesized(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    fn macro_return_type_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("macro-return-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = self.macro_return_type_is_valid(
                        substituted,
                        constraints,
                        substitutions,
                        seen,
                    );
                    seen.remove(&key);
                    return valid;
                }
                if constraints.contains_key(&name.name) {
                    let key = format!("macro-return-constraint:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let valid = constraints
                        .get(&name.name)
                        .and_then(|constraint| constraint.as_ref())
                        .is_some_and(|constraint| {
                            self.macro_return_type_is_valid(
                                constraint,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                    seen.remove(&key);
                    return valid;
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("macro-return-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let valid =
                        self.macro_return_type_is_valid(&alias.target, constraints, &merged, seen);
                    seen.remove(&key);
                    return valid;
                }
                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                if canonical == "void" && arguments.is_empty() {
                    return true;
                }
                if let Some(imported) = imported {
                    if imported.module == "std/ast" {
                        return is_ast_node_name(&imported.canonical);
                    }
                    return false;
                }
                if self.environment.has_local_declaration(&name.name) {
                    return false;
                }
                if is_array_type_name(canonical) {
                    return arguments.len() == 1
                        && self.macro_target_type_is_valid(
                            &arguments[0],
                            constraints,
                            substitutions,
                            seen,
                        );
                }
                if canonical == "Union" {
                    return arguments.len() >= 2
                        && arguments.iter().all(|argument| {
                            self.macro_return_type_is_valid(
                                argument,
                                constraints,
                                substitutions,
                                seen,
                            )
                        });
                }
                if is_ast_node_name(&name.name) {
                    return true;
                }
                if self.environment.classes.contains(&name.name)
                    || self.environment.enums.contains_key(&name.name)
                    || self.environment.annotations.contains(&name.name)
                    || self.environment.interfaces.contains_key(&name.name)
                {
                    return false;
                }
                if self.macro_type_name_is_known_invalid(canonical) {
                    return false;
                }
                true
            }
            TypeNodeKind::Qualified { name, .. } => {
                let Some(last) = name.segments.last() else {
                    return true;
                };
                let Some(first) = name.segments.first() else {
                    return true;
                };
                if self.environment.has_local_declaration(&first.name) {
                    return false;
                }
                if self.environment.ast_namespaces.contains(&first.name) {
                    return is_ast_node_name(&last.name);
                }
                if self.environment.imports.contains_key(&first.name) {
                    return false;
                }
                if is_ast_node_name(&last.name) {
                    return true;
                }
                if self.macro_type_name_is_known_invalid(&last.name) {
                    return false;
                }
                true
            }
            TypeNodeKind::Array(inner) => {
                self.macro_target_type_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::Tuple(elements) => elements.iter().all(|element| {
                self.macro_return_sequence_element_is_valid(
                    element,
                    constraints,
                    substitutions,
                    seen,
                )
            }),
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_type_is_valid(inner, constraints, substitutions, seen)
            }
            _ => false,
        }
    }

    fn macro_return_sequence_element_is_valid(
        &self,
        type_node: &TypeNode,
        constraints: &HashMap<String, Option<TypeNode>>,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
    ) -> bool {
        match &type_node.kind {
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.macro_return_sequence_element_is_valid(inner, constraints, substitutions, seen)
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self
                .macro_return_sequence_element_is_valid(
                    type_node,
                    constraints,
                    substitutions,
                    seen,
                ),
            _ => self.macro_target_type_is_valid(type_node, constraints, substitutions, seen),
        }
    }

    fn merge_type_parameter_substitutions(
        &self,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
        outer: &HashMap<String, TypeNode>,
    ) -> HashMap<String, TypeNode> {
        let mut merged = outer.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(argument) = arguments.get(index) {
                merged.insert(parameter.name.name.clone(), argument.clone());
            } else if let Some(default) = &parameter.default {
                merged.insert(parameter.name.name.clone(), default.clone());
            }
        }
        merged
    }

    fn annotation_type_name_is_known_invalid(&self, name: &str) -> bool {
        matches!(
            name,
            "Symbol"
                | "unknown"
                | "void"
                | "never"
                | "Object"
                | "Promise"
                | "Function"
                | "Number"
                | "String"
                | "Boolean"
                | "BigInt"
                | "null"
                | "undefined"
        ) || is_ast_node_name(name)
            || stdlib::is_constructor(name)
            || is_known_std_non_ast_type(name)
            || self.environment.classes.contains(name)
            || self.environment.interfaces.contains_key(name)
            || self.environment.annotations.contains(name)
    }

    fn macro_type_name_is_known_invalid(&self, name: &str) -> bool {
        matches!(
            name,
            "Number"
                | "String"
                | "Boolean"
                | "BigInt"
                | "Symbol"
                | "unknown"
                | "void"
                | "never"
                | "null"
                | "undefined"
                | "Object"
                | "Promise"
                | "Function"
                | "Array"
                | "ReadonlyArray"
        ) || stdlib::is_constructor(name)
            || is_builtin_constant_enum(name)
            || is_known_std_non_ast_type(name)
            || self.environment.classes.contains(name)
            || self.environment.enums.contains_key(name)
            || self.environment.annotations.contains(name)
            || self.environment.interfaces.contains_key(name)
    }

    fn validate_retention_meta_arguments(&mut self, annotation: &'a Annotation) {
        if annotation.arguments.len() != 1 {
            self.error(
                annotation.span,
                "`@Retention` requires exactly one retention policy",
            );
            return;
        }
        let expression = match &annotation.arguments[0] {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                self.error(
                    type_node.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
            AnnotationArgument::Spread(spread) => {
                self.error(
                    spread.span,
                    "`@Retention` requires a retention-policy enum value",
                );
                return;
            }
        };
        let valid = self
            .semantics
            .std_enum_member(expression, StdEnum::RetentionPolicy)
            .is_some_and(|member| matches!(member, "Source" | "Binary" | "Runtime"));
        if !valid {
            self.error(
                expression.span,
                "`@Retention` requires RetentionPolicy.Source, RetentionPolicy.Binary, or RetentionPolicy.Runtime",
            );
        }
    }

    fn validate_target_meta_arguments(&mut self, annotation: &'a Annotation) {
        if annotation.arguments.is_empty() {
            self.error(
                annotation.span,
                "`@Target` requires at least one annotation target",
            );
            return;
        }
        for argument in &annotation.arguments {
            let AnnotationArgument::Expression(expression) = argument else {
                self.error(
                    annotation.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            let Some(target) = self
                .semantics
                .std_enum_member(expression, StdEnum::AnnotationTarget)
            else {
                self.error(
                    expression.span,
                    "`@Target` arguments must be annotation-target enum values",
                );
                continue;
            };
            if AnnotationTarget::from_name(target).is_none() {
                self.error(
                    expression.span,
                    format!("unknown annotation target `{target}`"),
                );
            }
        }
    }

    fn check_annotations(
        &mut self,
        target: Option<AnnotationTarget>,
        target_span: Span,
        annotations: &'a [Annotation],
    ) {
        if let Some(interface) =
            target.filter(|target| *target == AnnotationTarget::InterfaceDeclaration)
        {
            let _ = interface;
            self.check_transparent_interface_annotations(annotations);
        }
        self.check_annotations_impl(target, target_span, annotations);
    }

    fn check_transparent_interface_annotations(&mut self, annotations: &'a [Annotation]) {
        for annotation in annotations {
            if !self
                .semantics
                .is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
            {
                continue;
            }
            if !annotation.arguments.is_empty() {
                self.error(annotation.span, "`@Transparent` does not accept arguments");
            }
            self.check_transparent_interface_target(annotation);
        }
    }

    fn check_transparent_interface_target(&mut self, annotation: &'a Annotation) {
        let declarations = self.environment.transparent_interfaces.clone();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for interface in &declarations {
            *counts.entry(interface.name.name.clone()).or_default() += 1;
        }
        for interface in &declarations {
            if counts
                .get(&interface.name.name)
                .copied()
                .unwrap_or_default()
                > 1
            {
                self.error(
                    annotation.span,
                    format!(
                        "`@Transparent` interface `{}` cannot have declaration merges",
                        interface.name.name
                    ),
                );
            }
            if !interface.members.is_empty() {
                self.error(
                    annotation.span,
                    "`@Transparent` interfaces must have an empty body",
                );
            }
            let has_default_method = interface.members.iter().any(|member| match &member.kind {
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => method.body.is_some(),
                _ => false,
            });
            if has_default_method {
                self.error(
                    annotation.span,
                    "`@Transparent` interfaces cannot declare default methods",
                );
            }
        }
    }

    fn check_import_annotations(&mut self, annotations: &'a [Annotation]) {
        for annotation in annotations {
            let name = annotation_name(annotation);
            match self.semantics.resolve_annotation(&annotation.name) {
                AnnotationSymbol::Macro | AnnotationSymbol::External => {}
                AnnotationSymbol::UserAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!(
                            "ordinary annotation `@{name}` cannot modify an import; only macros may do so"
                        ),
                    );
                }
                AnnotationSymbol::BuiltinMacro(BuiltinMacro::Transparent) => {
                    self.error(
                        annotation.span,
                        "`@Transparent` is only allowed on interface declarations",
                    );
                }
                AnnotationSymbol::BuiltinMacro(builtin) => {
                    self.validate_conditional_macro_arguments(annotation, builtin);
                }
                AnnotationSymbol::MetaAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!("built-in meta-annotation `@{name}` cannot modify an import"),
                    );
                }
                AnnotationSymbol::Diagnostic => {
                    self.error(
                        annotation.span,
                        "`@Diagnostic` is only valid as a nested annotation value",
                    );
                }
                AnnotationSymbol::StdEnum(_)
                | AnnotationSymbol::Namespace(_)
                | AnnotationSymbol::Unknown => {
                    self.unknown_annotation(annotation, &name);
                }
            }
        }
    }

    fn check_macro_annotations(&mut self, annotations: &'a [Annotation]) {
        self.check_annotations_impl(None, Span::empty(0), annotations);
    }

    fn check_annotations_impl(
        &mut self,
        target: Option<AnnotationTarget>,
        target_span: Span,
        annotations: &'a [Annotation],
    ) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for annotation in annotations {
            let name = annotation_name(annotation);
            match self.semantics.resolve_annotation(&annotation.name) {
                AnnotationSymbol::UserAnnotation(rule) => {
                    if let Some(target) = target {
                        if rule
                            .targets
                            .as_ref()
                            .is_some_and(|targets| !targets.contains(&target))
                        {
                            self.error(
                                annotation.span,
                                format!(
                                    "annotation `@{name}` is not allowed on a {}",
                                    target.description()
                                ),
                            );
                        }
                    } else {
                        self.error(
                            annotation.span,
                            format!("annotation `@{name}` is not allowed in this position"),
                        );
                    }

                    let count = counts
                        .entry(self.annotation_identity(annotation, &rule))
                        .or_insert(0);
                    *count += 1;
                    if *count > 1 && !rule.repeatable {
                        self.error(
                            annotation.span,
                            format!("annotation `@{name}` is not repeatable"),
                        );
                    }
                    match self.evaluate_annotation_call_with_rule(annotation, &rule) {
                        Ok(ConstantValue::Annotation { name: identity, .. }) => {
                            if let (Some(target), Some(scope)) = (target, self.declaration_scope())
                            {
                                let site = AnnotationSite {
                                    path: scope.path.to_owned(),
                                    span: target_span,
                                };
                                self.metadata.declarations.push((
                                    EffectiveAnnotation {
                                        identity,
                                        retention: rule.retention,
                                        target,
                                        declared_on: site.clone(),
                                        effective_on: site,
                                        application_span: annotation.span,
                                    },
                                    rule.inherited,
                                    rule.repeatable,
                                ));
                            }
                        }
                        Ok(_) => {}
                        Err(error) => self.report_constant_error(error),
                    }
                }
                AnnotationSymbol::Macro | AnnotationSymbol::External => {}
                AnnotationSymbol::BuiltinMacro(BuiltinMacro::Transparent) => {
                    if target != Some(AnnotationTarget::InterfaceDeclaration) {
                        self.error(
                            annotation.span,
                            "`@Transparent` is only allowed on interface declarations",
                        );
                    }
                }
                AnnotationSymbol::BuiltinMacro(builtin) => {
                    self.validate_conditional_macro_arguments(annotation, builtin);
                }
                AnnotationSymbol::MetaAnnotation(_) => {
                    self.error(
                        annotation.span,
                        format!(
                            "built-in meta-annotation `@{name}` is only allowed on annotation declarations"
                        ),
                    );
                }
                AnnotationSymbol::Diagnostic => {
                    self.error(
                        annotation.span,
                        "`@Diagnostic` is only valid as a nested annotation value",
                    );
                }
                AnnotationSymbol::StdEnum(_)
                | AnnotationSymbol::Namespace(_)
                | AnnotationSymbol::Unknown => {
                    self.unknown_annotation(annotation, &name);
                }
            }
        }
    }

    fn unknown_annotation(&mut self, annotation: &'a Annotation, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            annotation.span,
            "unknown-annotation",
            format!("unknown annotation or macro `@{name}`"),
        ));
    }

    fn validate_conditional_macro_arguments(
        &mut self,
        annotation: &'a Annotation,
        builtin: BuiltinMacro,
    ) {
        self.diagnostics
            .extend(conditional_macro_argument_diagnostics(
                annotation,
                builtin,
                self.semantics,
            ));
    }

    fn validate_annotation_default(&mut self, expression: &'a Expression, type_node: &TypeNode) {
        match self.evaluate_annotation_constant(expression) {
            Ok(value) => {
                if !self.constant_matches_type(
                    &value,
                    type_node,
                    &HashMap::new(),
                    &mut HashSet::new(),
                    self.declaration_scope(),
                ) {
                    self.error_with_code(
                        expression.span,
                        ANNOTATION_PARAMETER_TYPE_CODE,
                        format!(
                            "annotation default value type `{}` is not assignable to parameter type `{}`",
                            value.category(),
                            annotation_type_display(type_node)
                        ),
                    );
                }
            }
            Err(error) => self.report_constant_error(error),
        }
    }

    fn validate_annotation_call(&mut self, annotation: &'a Annotation, rule: &UserAnnotationRule) {
        if let Err(error) = self.evaluate_annotation_call_with_rule(annotation, rule) {
            self.report_constant_error(error);
        }
    }

    fn report_constant_error(&mut self, error: ConstantEvaluationError) {
        let span = error.span;
        let (code, message) = split_constant_error(error);
        self.error_with_code(span, code, message);
    }

    fn annotation_identity(&self, annotation: &Annotation, rule: &UserAnnotationRule) -> String {
        match self
            .declaration_scope()
            .and_then(|scope| scope.lookup(&annotation.name.segments, annotation.span, true))
        {
            Some(LinkedType::Annotation { canonical, .. }) => canonical,
            _ => rule.identity.clone(),
        }
    }

    fn evaluate_annotation_call_with_rule(
        &mut self,
        annotation: &'a Annotation,
        rule: &UserAnnotationRule,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let name = annotation_name(annotation);
        let arguments = self.evaluate_annotation_arguments(annotation)?;
        let identity = self.annotation_identity(annotation, rule);
        let parameter_scope = self
            .declaration_scope()
            .map(|scope| scope.for_identity(&identity));
        let rest_index = rule
            .parameters
            .iter()
            .position(|parameter| parameter.is_rest);
        let positional_parameters = rest_index.unwrap_or(rule.parameters.len());
        if arguments.len() < rule.required_parameters {
            return Err(ConstantEvaluationError::new(
                annotation.span,
                format!(
                    "annotation `@{name}` received {} argument(s), which does not match its constructor parameters",
                    arguments.len()
                ),
            ));
        }
        if rest_index.is_none()
            && rule
                .maximum_parameters
                .is_some_and(|maximum| arguments.len() > maximum)
        {
            return Err(ConstantEvaluationError::new(
                annotation.span,
                format!(
                    "annotation `@{name}` received {} argument(s), which does not match its constructor parameters",
                    arguments.len()
                ),
            ));
        }

        let mut bound_arguments = Vec::with_capacity(arguments.len());
        for (index, parameter) in rule
            .parameters
            .iter()
            .enumerate()
            .take(positional_parameters)
        {
            let type_node = parameter.type_node.as_ref().ok_or_else(|| {
                ConstantEvaluationError::new(
                    annotation.span,
                    "annotation constructor parameters must declare a compile-time type",
                )
            })?;
            let argument = arguments.get(index);
            if argument.is_none_or(|argument| matches!(argument.value, ConstantValue::Undefined)) {
                if let Some(default) = &parameter.default_value {
                    let value = match default {
                        AnnotationDefault::Value(value) => value.clone(),
                        AnnotationDefault::Deferred(expression) => self
                            .compile_time
                            .as_ref()
                            .and_then(|context| {
                                context.annotation_default(
                                    &identity,
                                    expression,
                                    &self.evaluating_initializers,
                                )
                            })
                            .ok_or_else(|| {
                                ConstantEvaluationError::new(
                                annotation.span,
                                "annotation default requires its compile-time definition context",
                            )
                            })?
                            .map_err(|mut error| {
                                error.span = annotation.span;
                                error
                            })?,
                    };
                    bound_arguments.push(annotation_constant(value, annotation.span)?);
                    continue;
                }
                if parameter.is_optional {
                    bound_arguments.push(ConstantValue::Undefined);
                    continue;
                }
            }
            let Some(argument) = argument else {
                return Err(ConstantEvaluationError::new(
                    annotation.span,
                    format!("annotation `@{name}` received {} argument(s), which does not match its constructor parameters", arguments.len()),
                ));
            };
            if !self.constant_matches_type(
                &argument.value,
                type_node,
                &HashMap::new(),
                &mut HashSet::new(),
                parameter_scope,
            ) {
                return Err(ConstantEvaluationError::new(
                    argument.span,
                    format!(
                        "annotation argument type `{}` is not assignable to parameter type `{}`",
                        argument.value.category(),
                        annotation_type_display(type_node)
                    ),
                ));
            }
            bound_arguments.push(argument.value.clone());
        }
        if let Some(rest_index) = rest_index {
            let parameter = &rule.parameters[rest_index];
            let type_node = parameter.type_node.as_ref().ok_or_else(|| {
                ConstantEvaluationError::new(
                    annotation.span,
                    "annotation constructor parameters must declare a compile-time type",
                )
            })?;
            let element_type = match &type_node.kind {
                TypeNodeKind::Array(inner)
                | TypeNodeKind::Readonly(inner)
                | TypeNodeKind::Rest(inner) => inner.as_ref(),
                _ => type_node,
            };
            for argument in arguments.get(rest_index..).unwrap_or_default() {
                if !self.constant_matches_type(
                    &argument.value,
                    element_type,
                    &HashMap::new(),
                    &mut HashSet::new(),
                    parameter_scope,
                ) {
                    return Err(ConstantEvaluationError::new(
                        argument.span,
                        format!(
                            "annotation argument type `{}` is not assignable to rest parameter type `{}`",
                            argument.value.category(),
                            annotation_type_display(element_type)
                        ),
                    ));
                }
            }
            bound_arguments.push(ConstantValue::Array(
                arguments
                    .get(rest_index..)
                    .unwrap_or_default()
                    .iter()
                    .map(|argument| argument.value.clone())
                    .collect::<Vec<_>>()
                    .into(),
            ));
        }

        Ok(ConstantValue::Annotation {
            name: identity,
            arguments: bound_arguments,
        })
    }

    fn evaluate_annotation_arguments(
        &mut self,
        annotation: &'a Annotation,
    ) -> Result<Vec<EvaluatedConstant>, ConstantEvaluationError> {
        let mut values = Vec::new();
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => {
                    return Err(ConstantEvaluationError::new(
                        type_node.span,
                        "ordinary annotations cannot accept type-syntax arguments",
                    ));
                }
                AnnotationArgument::Expression(expression) => {
                    values.push(EvaluatedConstant {
                        span: expression.span,
                        value: self.evaluate_annotation_constant(expression)?,
                    });
                }
                AnnotationArgument::Spread(spread) => {
                    let value = self.evaluate_annotation_constant(&spread.argument)?;
                    let ConstantValue::Array(elements) = value else {
                        return Err(ConstantEvaluationError::new(
                            spread.span,
                            "annotation spread arguments must be compile-time constant arrays",
                        ));
                    };
                    values.extend(elements.snapshot().iter().cloned().map(|value| {
                        EvaluatedConstant {
                            span: spread.span,
                            value,
                        }
                    }));
                }
            }
        }
        Ok(values)
    }

    fn evaluate_annotation_constant(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        annotation_constant(self.evaluate_constant(expression)?, expression.span)
    }

    fn constant_binding(&self, name: &str) -> Option<(usize, &ConstantBinding<'a>)> {
        self.constant_scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, scope)| scope.get(name).map(|binding| (index, binding)))
    }

    fn identifier_constant_binding(
        &self,
        identifier: &Identifier,
    ) -> Option<(usize, &ConstantBinding<'a>)> {
        match identifier
            .quote_origin
            .as_deref()
            .map(|origin| &origin.module)
        {
            None => self.constant_binding(&identifier.name),
            Some(QuoteModule::Local) => {
                Some((0, self.constant_scopes.first()?.get(&identifier.name)?))
            }
            Some(_) => None,
        }
    }

    fn evaluate_constant_identifier(
        &mut self,
        identifier: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if let Some(origin) = identifier.quote_origin.as_deref() {
            if origin.module != QuoteModule::Local {
                return self.compile_time.as_ref().map_or_else(
                    || {
                        Err(ConstantEvaluationError::new(
                            origin.invocation,
                            format!(
                                "cannot find quoted constant `{}` in its definition scope",
                                identifier.name
                            ),
                        ))
                    },
                    |context| {
                        context
                            .quoted_constant(identifier, origin)
                            .map_err(crate::compile_time::into_constant_error)
                    },
                );
            }
        }
        match self.identifier_constant_binding(identifier) {
            Some((_, ConstantBinding::Value(value))) => Ok(value.clone()),
            Some((scope_index, &ConstantBinding::Initializer(initializer))) => {
                self.evaluate_constant_binding(&identifier.name, span, scope_index, initializer)
            }
            binding => {
                if binding.is_none() {
                    if let Some(result) = self.compile_time.as_ref().and_then(|context| {
                        context.imported_constant(
                            None,
                            identifier,
                            span,
                            &self.evaluating_initializers,
                        )
                    }) {
                        return result;
                    }
                }
                Err(ConstantEvaluationError::new(
                    span,
                    if identifier.name == "Symbol" {
                        "annotation values cannot contain Symbol values"
                    } else {
                        "annotation values must be compile-time constants; runtime variables and function values are not allowed"
                    },
                ))
            }
        }
    }

    fn evaluate_constant_binding(
        &mut self,
        name: &str,
        span: Span,
        scope_index: usize,
        initializer: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if self
            .evaluating_initializers
            .iter()
            .any(|&active| std::ptr::eq(active, initializer))
        {
            return Err(ConstantEvaluationError::new(
                span,
                format!("cyclic annotation constant dependency through `{name}`"),
            ));
        }
        if self.evaluating_initializers.len() >= 64 {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation constant initializer recursion limit exceeded",
            ));
        }

        // An initializer can see its declaration scope and its ancestors.
        let inner_scopes = self.constant_scopes.split_off(scope_index + 1);
        self.evaluating_initializers.push(initializer);
        let mut result = self.evaluate_constant(initializer);
        self.evaluating_initializers.pop();
        self.constant_scopes.extend(inner_scopes);
        if let Ok(value) = &mut result {
            if scope_index == 0 {
                if let Some(context) = &self.compile_time {
                    context.share_constant_array(name, initializer.span, value);
                }
            }
            self.constant_scopes[scope_index]
                .insert(name.to_owned(), ConstantBinding::Value(value.clone()));
        }
        result
    }

    fn evaluate_constant(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        Ok(self
            .evaluate_chain(expression)?
            .unwrap_or(ConstantValue::Undefined))
    }

    fn evaluate_chain(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        let value = match &expression.kind {
            ExpressionKind::NumberLiteral(text) => parse_number_literal(text)
                .filter(|value| value.is_finite())
                .map(ConstantValue::Number)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation number literal is not a finite constant",
                    )
                }),
            ExpressionKind::BigIntLiteral(text) => parse_bigint_literal(text)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation BigInt literal is outside the supported constant range",
                    )
                }),
            ExpressionKind::StringLiteral(string) => {
                Ok(ConstantValue::String(string.value.clone()))
            }
            ExpressionKind::BooleanLiteral(value) => Ok(ConstantValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(ConstantValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(ConstantValue::Undefined),
            ExpressionKind::Parenthesized(inner) => self.evaluate_constant(inner),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_constant(inner)?;
                crate::evaluation::checked_cast(
                    value,
                    type_node,
                    self.compile_time
                        .as_ref()
                        .and_then(|context| context.cast_types())
                        .unwrap_or(&self.environment.cast_types),
                    |_| false,
                )
                .map_err(|message| ConstantEvaluationError::new(expression.span, message))
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_constant(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            let value = self.evaluate_constant(&spread.argument)?;
                            let ConstantValue::Array(elements) = value else {
                                return Err(ConstantEvaluationError::new(
                                    spread.span,
                                    "annotation array spreads must be compile-time constant arrays",
                                ));
                            };
                            values.extend(elements.snapshot().iter().cloned());
                        }
                        ArrayElement::Hole => values.push(ConstantValue::Undefined),
                    }
                }
                Ok(ConstantValue::Array(values.into()))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_constant(operand)?;
                self.evaluate_unary(*operator, value, expression.span)
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.evaluate_binary(*operator, left, right, expression.span),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.evaluate_constant(condition)?;
                if constant_is_truthy(&condition) {
                    self.evaluate_constant(when_true)
                } else {
                    self.evaluate_constant(when_false)
                }
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                return self.evaluate_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    *optional,
                    expression.span,
                )
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                return self.evaluate_constant_member(object, property, *optional, expression.span);
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(object) = chain_receiver(self.evaluate_chain(object)?, *optional) else {
                    return Ok(None);
                };
                let index = self.evaluate_constant(index)?;
                evaluate_constant_index(&object, &index, expression.span)
            }
            ExpressionKind::Template(template) => self.evaluate_template(template),
            ExpressionKind::Annotation(annotation) => {
                let name = annotation_name(annotation);
                let AnnotationSymbol::UserAnnotation(rule) =
                    self.semantics.resolve_annotation(&annotation.name)
                else {
                    return Err(ConstantEvaluationError::new(
                        annotation.span,
                        format!("unknown nested annotation `@{name}`"),
                    ));
                };
                self.evaluate_annotation_call_with_rule(annotation, &rule)
            }
            ExpressionKind::Identifier(identifier) => {
                self.evaluate_constant_identifier(identifier, expression.span)
            }
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) | ExpressionKind::Class(_) => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain functions, closures, or class values",
                ))
            }
            ExpressionKind::New { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain class instances",
            )),
            ExpressionKind::Await(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain asynchronous expressions",
            )),
            ExpressionKind::Yield(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain yield expressions",
            )),
            ExpressionKind::Import(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain dynamic imports or Promise values",
            )),
            ExpressionKind::Update { .. } | ExpressionKind::Assignment { .. } => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain assignments or update expressions",
                ))
            }
            ExpressionKind::InstanceOf { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot depend on runtime `instanceof` checks",
            )),
            ExpressionKind::Match(match_expression) => {
                self.evaluate_constant_match(match_expression)
            }
            ExpressionKind::Quote(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain quote expressions",
            )),
            ExpressionKind::This | ExpressionKind::Super => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot use `this` or `super`",
            )),
        }?;
        Ok(Some(value))
    }

    fn evaluate_constant_match(
        &mut self,
        expression: &'a MatchExpression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let subject = self.evaluate_constant(&expression.subject)?;
        for arm in &expression.arms {
            let mut scope = ConstantScope::new();
            if !self.constant_pattern_matches(&arm.pattern, &subject, &mut scope)? {
                continue;
            }
            let value = self.with_constant_scope(scope, |evaluator| {
                if let Some(guard) = &arm.guard {
                    match evaluator.evaluate_constant(guard)? {
                        ConstantValue::Boolean(true) => {}
                        ConstantValue::Boolean(false) => return Ok(None),
                        _ => {
                            return Err(ConstantEvaluationError::new(
                                guard.span,
                                "annotation constant match guard must be Boolean",
                            ))
                        }
                    }
                }
                let value = match &arm.body {
                    MatchArmBody::Expression(result) => evaluator.evaluate_constant(result)?,
                    MatchArmBody::Block(block) => evaluator
                        .evaluate_constant_match_block(block)?
                        .ok_or_else(|| {
                        ConstantEvaluationError::new(
                            block.span,
                            "an annotation constant match arm must produce a value",
                        )
                    })?,
                };
                Ok(Some(value))
            })?;
            if let Some(value) = value {
                return Ok(value);
            }
        }
        Err(ConstantEvaluationError::new(
            expression.span,
            "annotation constant match has no matching arm",
        ))
    }

    fn evaluate_constant_match_block(
        &mut self,
        block: &'a BlockStatement,
    ) -> Result<Option<ConstantValue>, ConstantEvaluationError> {
        self.with_constant_scope(
            constant_scope_for_statements(&block.statements),
            |evaluator| {
                for (index, statement) in block.statements.iter().enumerate() {
                    let tail = index + 1 == block.statements.len();
                    if let Some(value) =
                        evaluator.evaluate_constant_match_statement(statement, tail)?
                    {
                        return Ok(Some(value));
                    }
                }
                Ok(None)
            },
        )
    }

    fn evaluate_constant_match_statement(
        &mut self,
        statement: &'a Statement,
        tail: bool,
    ) -> Result<Option<ConstantValue>, ConstantEvaluationError> {
        match &statement.kind {
            StatementKind::Expression(statement) => {
                if let ExpressionKind::Yield(yield_expression) = &statement.expression.kind {
                    if yield_expression.delegate {
                        return Err(ConstantEvaluationError::new(
                            yield_expression.span,
                            "annotation constant match cannot delegate yield",
                        ));
                    }
                    return match &yield_expression.argument {
                        Some(value) => self.evaluate_constant(value).map(Some),
                        None => Ok(Some(ConstantValue::Undefined)),
                    };
                }
                let value = self.evaluate_constant(&statement.expression)?;
                Ok((tail && !statement.has_semicolon).then_some(value))
            }
            StatementKind::Variable(variable) if variable.kind == VariableKind::Const => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        if let Some(name) = declaration.pattern.as_identifier() {
                            self.evaluate_constant_identifier(name, name.span)?;
                        } else {
                            self.evaluate_constant(initializer)?;
                        }
                    }
                }
                Ok(None)
            }
            StatementKind::Block(block) => self.evaluate_constant_match_block(block),
            StatementKind::If(statement) => {
                let branch = match self.evaluate_constant(&statement.condition)? {
                    ConstantValue::Boolean(true) => Some(statement.then_branch.as_ref()),
                    ConstantValue::Boolean(false) => statement.else_branch.as_deref(),
                    _ => {
                        return Err(ConstantEvaluationError::new(
                            statement.condition.span,
                            "annotation constant match condition must be Boolean",
                        ))
                    }
                };
                match branch {
                    Some(branch) => self.evaluate_constant_match_statement(branch, false),
                    None => Ok(None),
                }
            }
            StatementKind::Empty => Ok(None),
            _ => Err(ConstantEvaluationError::new(
                statement.span,
                "statement cannot be evaluated in an annotation constant match",
            )),
        }
    }

    fn constant_pattern_matches(
        &self,
        pattern: &Pattern,
        value: &ConstantValue,
        scope: &mut ConstantScope<'_>,
    ) -> Result<bool, ConstantEvaluationError> {
        self.constant_pattern_matches_inner(pattern, value, scope)
    }

    fn constant_pattern_matches_inner(
        &self,
        pattern: &Pattern,
        value: &ConstantValue,
        scope: &mut ConstantScope<'_>,
    ) -> Result<bool, ConstantEvaluationError> {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(name) => {
                scope.insert(name.name.clone(), ConstantBinding::Value(value.clone()));
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(constant_matches_pattern_literal(value, literal)),
            PatternKind::SpecialConstant(name) => Ok(match (&*name.name, value) {
                (name, ConstantValue::Number(value)) => {
                    crate::pattern_values::matches_special_number(name, *value)
                }
                _ => false,
            }),
            PatternKind::Type { binding, type_node } => {
                let matches = self.constant_matches_type(
                    value,
                    type_node,
                    &HashMap::new(),
                    &mut HashSet::new(),
                    self.declaration_scope(),
                );
                if matches {
                    if let Some(name) = binding {
                        scope.insert(name.name.clone(), ConstantBinding::Value(value.clone()));
                    }
                }
                Ok(matches)
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    let mut bindings = ConstantScope::new();
                    if self.constant_pattern_matches_inner(pattern, value, &mut bindings)? {
                        scope.extend(bindings);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Array(array) => {
                let ConstantValue::Array(values) = value else {
                    return Ok(false);
                };
                let (elements, rest) = match array.elements.split_last() {
                    Some((
                        Pattern {
                            kind: PatternKind::Rest(rest),
                            ..
                        },
                        elements,
                    )) => (elements, Some(rest.as_ref())),
                    _ => (array.elements.as_slice(), None),
                };
                if values.len() < elements.len()
                    || (rest.is_none() && values.len() != elements.len())
                {
                    return Ok(false);
                }
                for (element, value) in elements.iter().zip(values.snapshot().iter()) {
                    if !self.constant_pattern_matches_inner(element, value, scope)? {
                        return Ok(false);
                    }
                }
                match rest {
                    Some(rest) => self.constant_pattern_matches_inner(
                        rest,
                        &ConstantValue::Array(values.snapshot()[elements.len()..].to_vec().into()),
                        scope,
                    ),
                    None => Ok(true),
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload: None,
            } => {
                if let Some(LinkedType::Enum {
                    declaration,
                    canonical,
                }) = self
                    .declaration_scope()
                    .and_then(|scope| scope.lookup(&name.segments, name.span, true))
                {
                    nominal::enum_constant(&declaration, &canonical, member)?;
                    return Ok(
                        matches!(value, ConstantValue::Enum { name: owner, member: actual }
                        if *owner == nominal::enum_identity(&canonical, &declaration) && crate::pattern_values::same_enum_member(&declaration, actual, &member.name)),
                    );
                }
                let [identifier] = name.segments.as_slice() else {
                    return Ok(false);
                };
                let expected = self.constant_enum_member(identifier, member, pattern.span)?;
                if let (
                    ConstantValue::Enum {
                        name: owner,
                        member: actual,
                    },
                    Some((_, ConstantBinding::Enum(decl))),
                ) = (value, self.identifier_constant_binding(identifier))
                {
                    return Ok(*owner == identifier.name
                        && crate::pattern_values::same_enum_member(decl, actual, &member.name));
                }
                Ok(constant_strict_equal(value, &expected))
            }
            PatternKind::Enum { .. } => Ok(false),
            PatternKind::Rest(inner) => self.constant_pattern_matches_inner(inner, value, scope),
        }
    }

    fn evaluate_unary(
        &self,
        operator: UnaryOperator,
        value: ConstantValue,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        apply_constant_unary(operator, value, span)
    }

    fn evaluate_binary(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if matches!(
            operator,
            BinaryOperator::LogicalAnd
                | BinaryOperator::LogicalOr
                | BinaryOperator::NullishCoalescing
        ) {
            let left = self.evaluate_constant(left)?;
            let left_truthy = constant_is_truthy(&left);
            return match operator {
                BinaryOperator::LogicalAnd if !left_truthy => Ok(left),
                BinaryOperator::LogicalOr if left_truthy => Ok(left),
                BinaryOperator::NullishCoalescing
                    if !matches!(left, ConstantValue::Null | ConstantValue::Undefined) =>
                {
                    Ok(left)
                }
                _ => self.evaluate_constant(right),
            };
        }

        let left = self.evaluate_constant(left)?;
        let right = self.evaluate_constant(right)?;
        apply_constant_binary(operator, left, right, span)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_call(
        &mut self,
        callee: &'a Expression,
        type_arguments: &[TypeNode],
        arguments: &'a [CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        let mut members = Vec::new();
        let quote_origin = callee_path(callee, &mut members).and_then(|root| {
            root.quote_origin
                .as_deref()
                .map(|origin| (&root.name, origin))
        });
        if let Some((name, origin)) = quote_origin {
            if !matches!(origin.module, QuoteModule::Local | QuoteModule::Prelude) {
                return Err(ConstantEvaluationError::new(
                    origin.invocation,
                    format!(
                        "cannot evaluate quoted annotation callee `{name}` in its definition scope"
                    ),
                ));
            }
        }
        let standard = self
            .semantics
            .prelude_callee(callee, |name| match quote_origin {
                Some((_, origin)) if origin.module == QuoteModule::Local => self
                    .constant_scopes
                    .first()
                    .is_some_and(|scope| scope.contains_key(name)),
                Some(_) => false,
                None => self.constant_binding(name).is_some(),
            });
        let Some(conversion) = standard.and_then(ConstantConversion::from_std_name) else {
            if standard.is_none()
                && quote_origin.is_none_or(|(_, origin)| origin.module != QuoteModule::Prelude)
            {
                if let Some(compile_time) = &self.compile_time {
                    if let Some(callee_name) =
                        compile_time.compile_time_callee_name(callee, |name| {
                            quote_origin.is_none()
                                && self
                                    .constant_binding(name)
                                    .is_some_and(|(index, _)| index != 0)
                        })
                    {
                        let local_bindings = self
                            .constant_scopes
                            .iter()
                            .skip(1)
                            .flat_map(|scope| scope.keys().cloned())
                            .collect();
                        return compile_time
                            .call_named(
                                &callee_name,
                                arguments,
                                type_arguments,
                                span,
                                local_bindings,
                            )
                            .map(Some)
                            .map_err(crate::compile_time::into_constant_error);
                    }
                }
            }
            if optional || callee_contains_optional_link(callee) {
                if chain_receiver(self.evaluate_chain(callee)?, optional).is_none() {
                    return Ok(None);
                }
                self.evaluate_call_arguments(arguments)?;
            }
            let message = match &strip_parenthesized(callee).kind {
                _ if standard == Some("Symbol") => {
                    "annotation values cannot contain Symbol values"
                }
                ExpressionKind::Identifier(identifier) if identifier.name == "Promise" => {
                    "annotation values cannot contain Promise values"
                }
                ExpressionKind::Identifier(identifier)
                    if self.environment.imports.get(&identifier.name)
                        .is_none_or(|imported| imported.module == "std") =>
                {
                    "annotation values may only call the deterministic Number, String, Boolean, or BigInt conversions"
                }
                _ => "annotation values cannot contain ordinary function calls or Promise values",
            };
            return Err(ConstantEvaluationError::new(span, message));
        };
        if trailing_closure.is_some() || !type_arguments.is_empty() {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions cannot use generics or closures",
            ));
        }
        let values = self.evaluate_call_arguments(arguments)?;
        let [value] = values.as_slice() else {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions require exactly one argument",
            ));
        };
        apply_constant_conversion(conversion, value.clone(), span).map(Some)
    }

    fn evaluate_call_arguments(
        &mut self,
        arguments: &'a [CallArgument],
    ) -> Result<Vec<ConstantValue>, ConstantEvaluationError> {
        evaluate_call_arguments(
            arguments,
            |expr| self.evaluate_constant(expr),
            |span| {
                ConstantEvaluationError::new(
                    span,
                    "annotation spread arguments must be compile-time constant arrays",
                )
            },
        )
    }

    fn evaluate_constant_member(
        &mut self,
        object: &'a Expression,
        property: &Identifier,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        if let Some(path) = nominal::member_path(object) {
            let root = &path[0];
            if matches!(
                self.identifier_constant_binding(root),
                None | Some((_, ConstantBinding::Enum(_)))
            ) {
                if let Some(LinkedType::Enum {
                    declaration,
                    canonical,
                }) = self
                    .declaration_scope()
                    .and_then(|scope| scope.lookup(&path, object.span, true))
                {
                    return nominal::enum_constant(&declaration, &canonical, property).map(Some);
                }
            }
        }
        if let ExpressionKind::Identifier(identifier) = &strip_parenthesized(object).kind {
            let binding = self.identifier_constant_binding(identifier);
            let imported_value = binding.is_none()
                && identifier
                    .quote_origin
                    .as_deref()
                    .is_none_or(|origin| origin.module == QuoteModule::Local)
                && self
                    .compile_time
                    .as_ref()
                    .is_some_and(|context| context.has_named_constant_import(&identifier.name));
            if !imported_value
                && !matches!(
                    binding,
                    Some((
                        _,
                        ConstantBinding::Initializer(_) | ConstantBinding::Value(_)
                    ))
                )
            {
                if binding.is_none()
                    && identifier
                        .quote_origin
                        .as_deref()
                        .is_none_or(|origin| origin.module == QuoteModule::Local)
                {
                    if let Some(result) = self.compile_time.as_ref().and_then(|context| {
                        context.imported_constant(
                            Some(&identifier.name),
                            property,
                            span,
                            &self.evaluating_initializers,
                        )
                    }) {
                        return result.map(Some);
                    }
                }
                return self
                    .constant_enum_member(identifier, property, span)
                    .map(Some);
            }
        }
        let Some(value) = chain_receiver(self.evaluate_chain(object)?, optional) else {
            return Ok(None);
        };
        if property.name == "length" {
            return evaluate_constant_length(value, span).map(Some);
        }
        Err(ConstantEvaluationError::new(
            span,
            "annotation values must be compile-time constants; runtime member access is not allowed",
        ))
    }

    fn constant_enum_member(
        &self,
        identifier: &Identifier,
        property: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if let Some(origin) = identifier.quote_origin.as_deref() {
            if origin.module != QuoteModule::Local {
                return Err(ConstantEvaluationError::new(
                    origin.invocation,
                    format!(
                        "cannot evaluate quoted annotation member `{}.{}` in its definition scope",
                        identifier.name, property.name
                    ),
                ));
            }
        }
        if identifier.name == "Promise" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Promise values",
            ));
        }
        if identifier.name == "Symbol" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Symbol values",
            ));
        }
        if let Some((_, binding)) = self.identifier_constant_binding(identifier) {
            let ConstantBinding::Enum(declaration) = binding else {
                return Err(ConstantEvaluationError::new(
                    span,
                    "annotation values must be compile-time constants; runtime member access is not allowed",
                ));
            };
            if declaration
                .members
                .iter()
                .any(|member| member.fields.is_some())
            {
                return Err(ConstantEvaluationError::new(
                    span,
                    "annotation values cannot reference data-carrying enum variants",
                ));
            }
            if !declaration
                .members
                .iter()
                .any(|member| member.name.name == property.name)
            {
                return Err(ConstantEvaluationError::new(
                    span,
                    format!(
                        "unknown enum member `{}.{}`",
                        identifier.name, property.name
                    ),
                ));
            }
            return Ok(ConstantValue::Enum {
                name: identifier.name.clone(),
                member: property.name.clone(),
            });
        }

        let imported = self.environment.imports.get(&identifier.name);
        let canonical = imported.map_or(identifier.name.as_str(), |imported| {
            imported.canonical.as_str()
        });
        if imported.is_some_and(|imported| imported.module == "std")
            && stdlib::has_enum_member("std", canonical, &property.name)
        {
            return Ok(ConstantValue::Enum {
                name: canonical.to_owned(),
                member: property.name.clone(),
            });
        }
        if is_builtin_constant_enum(canonical) {
            return Err(ConstantEvaluationError::new(
                span,
                format!("unknown enum member `{}.{}`", canonical, property.name),
            ));
        }
        Err(ConstantEvaluationError::new(
            span,
            "annotation values must be compile-time constants; runtime member access is not allowed",
        ))
    }

    fn evaluate_template(
        &mut self,
        template: &'a TemplateLiteral,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if template.quasis.len() != template.expressions.len() + 1 {
            return Err(ConstantEvaluationError::new(
                template.span,
                "malformed template literal in annotation constant expression",
            ));
        }
        let mut value = Utf16String::default();
        for (index, quasi) in template.quasis.iter().enumerate() {
            push_cooked_utf16_quasi(&mut value, &quasi.raw);
            if let Some(expression) = template.expressions.get(index) {
                let expression_value = self.evaluate_constant(expression)?;
                let Some(expression_string) = constant_to_string(&expression_value) else {
                    return Err(ConstantEvaluationError::new(
                        expression.span,
                        format!(
                            "annotation template interpolation cannot convert `{}` to String",
                            expression_value.category()
                        ),
                    ));
                };
                value.push_string(&expression_string);
            }
        }
        Ok(ConstantValue::from_utf16_string(value))
    }

    fn constant_matches_type(
        &self,
        value: &ConstantValue,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
        seen: &mut HashSet<String>,
        scope: Option<DeclarationScope<'_>>,
    ) -> bool {
        if let Some(ty) = scope.and_then(|scope| scope.nominal_type(type_node)) {
            match ty {
                LinkedType::Annotation { canonical, .. } => {
                    return matches!(value, ConstantValue::Annotation { name, .. } if *name == canonical)
                }
                LinkedType::Enum {
                    declaration,
                    canonical,
                } => {
                    return matches!(value, ConstantValue::Enum { name, .. } if *name == nominal::enum_identity(&canonical, &declaration))
                }
                _ => {}
            }
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(substituted) = substitutions.get(&name.name) {
                    let key = format!("annotation-value-substitution:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let matches =
                        self.constant_matches_type(value, substituted, substitutions, seen, scope);
                    seen.remove(&key);
                    return matches;
                }
                if self.environment.annotations.contains(&name.name) {
                    return matches!(
                        value,
                        ConstantValue::Annotation {
                            name: value_name,
                            ..
                        } if self.semantics.rules.get(&name.name).is_some_and(|rule| rule.identity == *value_name)
                    );
                }
                if let Some(enum_info) = self.environment.enums.get(&name.name) {
                    return enum_info.constant
                        && matches!(
                            value,
                            ConstantValue::Enum {
                                name: value_name,
                                ..
                            } if value_name == &name.name
                        );
                }
                if let Some(alias) = self.environment.aliases.get(&name.name) {
                    let key = format!("annotation-value-alias:{}", name.name);
                    if !seen.insert(key.clone()) {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &alias.type_parameters,
                        arguments,
                        substitutions,
                    );
                    let matches =
                        self.constant_matches_type(value, &alias.target, &merged, seen, scope);
                    seen.remove(&key);
                    return matches;
                }
                if self.environment.classes.contains(&name.name) {
                    return false;
                }
                if let Some(interface) = self.environment.interfaces.get(&name.name) {
                    if !interface.transparent {
                        return false;
                    }
                    if interface.extends.is_empty() {
                        return true;
                    }
                    let merged = self.merge_type_parameter_substitutions(
                        &interface.type_parameters,
                        arguments,
                        substitutions,
                    );
                    return interface.extends.iter().any(|extended| {
                        self.constant_matches_type(value, extended, &merged, seen, scope)
                    });
                }

                let imported = self.environment.imports.get(&name.name);
                let canonical =
                    imported.map_or(name.name.as_str(), |imported| imported.canonical.as_str());
                match canonical {
                    "Number" => matches!(value, ConstantValue::Number(_)),
                    "String" => value.is_string(),
                    "Boolean" => matches!(value, ConstantValue::Boolean(_)),
                    "BigInt" => matches!(value, ConstantValue::BigInt(_)),
                    "null" => matches!(value, ConstantValue::Null),
                    "undefined" => matches!(value, ConstantValue::Undefined),
                    "Array" | "ReadonlyArray" if arguments.len() == 1 => {
                        matches!(
                            value,
                            ConstantValue::Array(elements)
                                if elements.snapshot().iter().all(|element| {
                                    self.constant_matches_type(
                                        element,
                                        &arguments[0],
                                        substitutions,
                                        seen,
                                        scope,
                                    )
                                })
                        )
                    }
                    canonical if is_builtin_constant_enum(canonical) => matches!(
                        value,
                        ConstantValue::Enum {
                            name: value_name,
                            ..
                        } if value_name == canonical
                    ),
                    _ if imported.is_some_and(|imported| imported.module.starts_with("std")) => {
                        false
                    }
                    _ => false,
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(last) = name.segments.last() else {
                    return false;
                };
                if name
                    .segments
                    .first()
                    .is_some_and(|first| self.environment.ast_namespaces.contains(&first.name))
                {
                    return false;
                }
                match last.name.as_str() {
                    "Number" => matches!(value, ConstantValue::Number(_)),
                    "String" => value.is_string(),
                    "Boolean" => matches!(value, ConstantValue::Boolean(_)),
                    "BigInt" => matches!(value, ConstantValue::BigInt(_)),
                    "null" => matches!(value, ConstantValue::Null),
                    "undefined" => matches!(value, ConstantValue::Undefined),
                    "Array" | "ReadonlyArray" if arguments.len() == 1 => {
                        matches!(
                            value,
                            ConstantValue::Array(elements)
                                if elements.snapshot().iter().all(|element| {
                                    self.constant_matches_type(
                                        element,
                                        &arguments[0],
                                        substitutions,
                                        seen,
                                        scope,
                                    )
                                })
                        )
                    }
                    canonical if is_builtin_constant_enum(canonical) => matches!(
                        value,
                        ConstantValue::Enum {
                            name: value_name,
                            ..
                        } if value_name == canonical
                    ),
                    _ => true,
                }
            }
            TypeNodeKind::Array(inner) => match value {
                ConstantValue::Array(elements) => elements.snapshot().iter().all(|element| {
                    self.constant_matches_type(element, inner, substitutions, seen, scope)
                }),
                _ => false,
            },
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.constant_matches_type(value, inner, substitutions, seen, scope)
            }
            TypeNodeKind::Tuple(elements) => match value {
                ConstantValue::Array(values) => {
                    values.len() == elements.len()
                        && values
                            .snapshot()
                            .iter()
                            .zip(elements)
                            .all(|(value, element)| {
                                self.constant_matches_type(
                                    value,
                                    element,
                                    substitutions,
                                    seen,
                                    scope,
                                )
                            })
                }
                _ => false,
            },
            TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.constant_matches_type(value, inner, substitutions, seen, scope),
            TypeNodeKind::Literal(literal) => constant_matches_literal(value, literal),
            _ => false,
        }
    }
}

pub(crate) fn parse_number_literal(text: &str) -> Option<f64> {
    parse_numeric_text(text, true)
}

fn split_constant_error(error: ConstantEvaluationError) -> (&'static str, String) {
    let message = error.message;
    match message.strip_prefix('[') {
        Some(rest) => match rest.split_once("] ") {
            Some((code, message)) if code == crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE => (
                crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE,
                message.to_owned(),
            ),
            _ => (ANNOTATION_PARAMETER_TYPE_CODE, message),
        },
        None => (ANNOTATION_PARAMETER_TYPE_CODE, message),
    }
}

pub(crate) fn parse_bigint_literal(text: &str) -> Option<i128> {
    parse_bigint_text(text.strip_suffix('n').unwrap_or(text), true)
}

fn parse_numeric_text(text: &str, allow_separators: bool) -> Option<f64> {
    let normalized = if allow_separators {
        text.replace('_', "")
    } else {
        text.to_owned()
    };
    let Some(prefix) = normalized.get(..2) else {
        return normalized.parse::<f64>().ok();
    };
    let radix = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => return normalized.parse::<f64>().ok(),
    };
    u128::from_str_radix(&normalized[2..], radix)
        .ok()
        .map(|value| value as f64)
}

fn parse_bigint_text(text: &str, allow_separators: bool) -> Option<i128> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if allow_separators {
        trimmed.replace('_', "")
    } else {
        trimmed.to_owned()
    };
    let (negative, unsigned) = match normalized.as_bytes().first() {
        Some(b'-') => (true, &normalized[1..]),
        Some(b'+') => (false, &normalized[1..]),
        _ => (false, normalized.as_str()),
    };
    let (radix, digits) = if let Some(digits) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))
    {
        (16, digits)
    } else if let Some(digits) = unsigned
        .strip_prefix("0o")
        .or_else(|| unsigned.strip_prefix("0O"))
    {
        (8, digits)
    } else if let Some(digits) = unsigned
        .strip_prefix("0b")
        .or_else(|| unsigned.strip_prefix("0B"))
    {
        (2, digits)
    } else {
        (10, unsigned)
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == i128::MAX as u128 + 1 {
            Some(i128::MIN)
        } else {
            i128::try_from(magnitude).ok()?.checked_neg()
        }
    } else {
        i128::try_from(magnitude).ok()
    }
}

fn finite_number(value: f64, span: Span) -> Result<ConstantValue, ConstantEvaluationError> {
    if value.is_finite() {
        Ok(ConstantValue::Number(value))
    } else {
        Err(ConstantEvaluationError::new(
            span,
            "annotation constant expression produced a non-finite Number",
        ))
    }
}

pub(crate) fn constant_is_truthy(value: &ConstantValue) -> bool {
    match value {
        ConstantValue::Number(value) => *value != 0.0 && !value.is_nan(),
        ConstantValue::BigInt(value) => *value != 0,
        ConstantValue::String(value) => !value.is_empty(),
        ConstantValue::Boolean(value) => *value,
        ConstantValue::Null | ConstantValue::Undefined => false,
        ConstantValue::UnpairedString(_)
        | ConstantValue::Array(_)
        | ConstantValue::Enum { .. }
        | ConstantValue::Annotation { .. } => true,
    }
}

fn annotation_constant(
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let ConstantValue::Array(array) = &value {
        if !crate::evaluation::array_is_finite(array, ConstantValue::as_array) {
            return Err(ConstantEvaluationError::new_with_code(
                span,
                crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE,
                "cyclic array cannot be materialized as an annotation constant",
            ));
        }
        array.freeze(ConstantValue::as_array);
    }
    Ok(value)
}

pub(crate) fn constant_to_string(value: &ConstantValue) -> Option<Utf16String> {
    if value
        .as_array()
        .is_some_and(|array| !crate::evaluation::array_is_finite(array, ConstantValue::as_array))
    {
        return None;
    }
    finite_constant_to_string(value)
}

fn finite_constant_to_string(value: &ConstantValue) -> Option<Utf16String> {
    match value {
        ConstantValue::Number(value) => Some(number_to_string(*value).into()),
        ConstantValue::BigInt(value) => Some(value.to_string().into()),
        ConstantValue::String(value) => Some(value.as_str().into()),
        ConstantValue::UnpairedString(value) => Some(value.clone()),
        ConstantValue::Boolean(value) => Some(value.to_string().into()),
        ConstantValue::Null => Some("null".into()),
        ConstantValue::Undefined => Some("undefined".into()),
        ConstantValue::Array(elements) => {
            let mut value = Utf16String::default();
            for (index, element) in elements.snapshot().iter().enumerate() {
                if index != 0 {
                    value.push_str(",");
                }
                if !matches!(element, ConstantValue::Null | ConstantValue::Undefined) {
                    value.push_string(&finite_constant_to_string(element)?);
                }
            }
            Some(value)
        }
        ConstantValue::Enum { .. } | ConstantValue::Annotation { .. } => None,
    }
}

fn number_to_string(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn number_to_uint32(value: f64) -> u32 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    value.trunc().rem_euclid(4_294_967_296.0) as u32
}

fn number_to_int32(value: f64) -> i32 {
    number_to_uint32(value) as i32
}

pub(crate) fn apply_constant_unary(
    operator: UnaryOperator,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        UnaryOperator::Not => Ok(ConstantValue::Boolean(!constant_is_truthy(&value))),
        UnaryOperator::Negate => match value {
            ConstantValue::Number(value) => {
                let value = -value;
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression produced a non-finite Number",
                    ))
                }
            }
            ConstantValue::BigInt(value) => value
                .checked_neg()
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt negation is outside the supported constant range",
                    )
                }),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary negation requires a Number or BigInt, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::Positive => match value {
            ConstantValue::Number(value) => {
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression produced a non-finite Number",
                    ))
                }
            }
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary plus requires a Number, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::BitwiseNot => match value {
            ConstantValue::Number(value) => {
                Ok(ConstantValue::Number(f64::from(!number_to_int32(value))))
            }
            ConstantValue::BigInt(value) => Ok(ConstantValue::BigInt(!value)),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation bitwise negation requires a Number or BigInt, found `{}`",
                    value.category()
                ),
            )),
        },
    }
}

pub(crate) fn apply_constant_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        BinaryOperator::Add => match (left, right) {
            (ConstantValue::String(left), ConstantValue::String(right)) => {
                Ok(ConstantValue::String(left + &right))
            }
            (left, right) if left.is_string() || right.is_string() => {
                let Some(mut left) = constant_to_string(&left) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                let Some(right) = constant_to_string(&right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                left.push_string(&right);
                Ok(ConstantValue::from_utf16_string(left))
            }
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left + right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_add(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt addition is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("addition", &left, &right, span),
        },
        BinaryOperator::Subtract => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left - right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_sub(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt subtraction is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("subtraction", &left, &right, span),
        },
        BinaryOperator::Multiply => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left * right, span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => left
                .checked_mul(right)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt multiplication is outside the supported constant range",
                    )
                }),
            (left, right) => numeric_operand_mismatch("multiplication", &left, &right, span),
        },
        BinaryOperator::Divide => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_number(left / right, span)
                }
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    left.checked_div(right)
                        .map(ConstantValue::BigInt)
                        .ok_or_else(|| {
                            ConstantEvaluationError::new(
                                span,
                                "annotation BigInt division is outside the supported constant range",
                            )
                        })
                }
            }
            (left, right) => numeric_operand_mismatch("division", &left, &right, span),
        },
        BinaryOperator::Remainder => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_number(left % right, span)
                }
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    left.checked_rem(right)
                        .map(ConstantValue::BigInt)
                        .ok_or_else(|| {
                            ConstantEvaluationError::new(
                                span,
                                "annotation BigInt remainder is outside the supported constant range",
                            )
                        })
                }
            }
            (left, right) => numeric_operand_mismatch("remainder", &left, &right, span),
        },
        BinaryOperator::Exponent => match (left, right) {
            (ConstantValue::Number(left), ConstantValue::Number(right)) => {
                finite_number(left.powf(right), span)
            }
            (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
                let Ok(exponent) = u32::try_from(right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation BigInt exponent must be a non-negative 32-bit integer",
                    ));
                };
                left.checked_pow(exponent)
                    .map(ConstantValue::BigInt)
                    .ok_or_else(|| {
                        ConstantEvaluationError::new(
                            span,
                            "annotation BigInt exponentiation is outside the supported constant range",
                        )
                    })
            }
            (left, right) => numeric_operand_mismatch("exponentiation", &left, &right, span),
        },
        BinaryOperator::Equal | BinaryOperator::StrictEqual => {
            Ok(ConstantValue::Boolean(constant_strict_equal(&left, &right)))
        }
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => Ok(ConstantValue::Boolean(
            !constant_strict_equal(&left, &right),
        )),
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            let ordering = constant_ordering(&left, &right, span)?;
            let value = match operator {
                BinaryOperator::Less => ordering == std::cmp::Ordering::Less,
                BinaryOperator::LessEqual => ordering != std::cmp::Ordering::Greater,
                BinaryOperator::Greater => ordering == std::cmp::Ordering::Greater,
                BinaryOperator::GreaterEqual => ordering != std::cmp::Ordering::Less,
                _ => false,
            };
            Ok(ConstantValue::Boolean(value))
        }
        BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => apply_bitwise_binary(operator, left, right, span),
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => Err(ConstantEvaluationError::new(
            span,
            "annotation logical operators require compile-time evaluable branches",
        )),
    }
}

fn numeric_operand_mismatch(
    operation: &str,
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    Err(ConstantEvaluationError::new(
        span,
        format!(
            "annotation {operation} requires matching Number or BigInt operands, found `{}` and `{}`",
            left.category(),
            right.category()
        ),
    ))
}

fn constant_strict_equal(left: &ConstantValue, right: &ConstantValue) -> bool {
    match (left, right) {
        (ConstantValue::Array(left), ConstantValue::Array(right)) => left.identical(right),
        _ => left == right,
    }
}

fn constant_ordering(
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<std::cmp::Ordering, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Number(left), ConstantValue::Number(right)) => {
            left.partial_cmp(right).ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation comparison is not deterministic for NaN",
                )
            })
        }
        (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => Ok(left.cmp(right)),
        (ConstantValue::Boolean(left), ConstantValue::Boolean(right)) => Ok(left.cmp(right)),
        _ => match (left.string_units(), right.string_units()) {
            (Some(left), Some(right)) => Ok(left.cmp(right)),
            _ => Err(ConstantEvaluationError::new(
                span,
                "annotation comparison requires two compatible primitive constants",
            )),
        },
    }
}

fn apply_bitwise_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Number(left), ConstantValue::Number(right)) => {
            let left = number_to_int32(left);
            let right = number_to_int32(right);
            let value = match operator {
                BinaryOperator::ShiftLeft => left.wrapping_shl(number_to_uint32(right as f64) & 31),
                BinaryOperator::ShiftRight => {
                    left.wrapping_shr(number_to_uint32(right as f64) & 31)
                }
                BinaryOperator::UnsignedShiftRight => {
                    let value = (left as u32).wrapping_shr(number_to_uint32(right as f64) & 31);
                    return Ok(ConstantValue::Number(f64::from(value)));
                }
                BinaryOperator::BitwiseAnd => left & right,
                BinaryOperator::BitwiseOr => left | right,
                BinaryOperator::BitwiseXor => left ^ right,
                _ => {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "unsupported annotation bitwise operator",
                    ));
                }
            };
            Ok(ConstantValue::Number(f64::from(value)))
        }
        (ConstantValue::BigInt(left), ConstantValue::BigInt(right)) => {
            let value = match operator {
                BinaryOperator::ShiftLeft => {
                    let Ok(shift) = u32::try_from(right) else {
                        return Err(ConstantEvaluationError::new(
                            span,
                            "annotation BigInt shift must be a non-negative 32-bit integer",
                        ));
                    };
                    left.checked_shl(shift)
                }
                BinaryOperator::ShiftRight => {
                    let Ok(shift) = u32::try_from(right) else {
                        return Err(ConstantEvaluationError::new(
                            span,
                            "annotation BigInt shift must be a non-negative 32-bit integer",
                        ));
                    };
                    left.checked_shr(shift)
                }
                BinaryOperator::BitwiseAnd => Some(left & right),
                BinaryOperator::BitwiseOr => Some(left | right),
                BinaryOperator::BitwiseXor => Some(left ^ right),
                BinaryOperator::UnsignedShiftRight => {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation BigInt values do not support unsigned right shift",
                    ));
                }
                _ => None,
            };
            value.map(ConstantValue::BigInt).ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation BigInt bitwise expression is outside the supported constant range",
                )
            })
        }
        (left, right) => numeric_operand_mismatch("bitwise operation", &left, &right, span),
    }
}

pub(crate) enum ConstantConversion {
    Number,
    String,
    Boolean,
    BigInt,
}

impl ConstantConversion {
    pub(crate) fn from_std_name(name: &str) -> Option<Self> {
        match name {
            "Number" => Some(Self::Number),
            "String" => Some(Self::String),
            "Boolean" => Some(Self::Boolean),
            "BigInt" => Some(Self::BigInt),
            _ => None,
        }
    }
}

pub(crate) fn apply_constant_conversion(
    conversion: ConstantConversion,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match conversion {
        ConstantConversion::Number => match value {
            ConstantValue::Number(value) => {
                if value.is_finite() {
                    Ok(ConstantValue::Number(value))
                } else {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation Number conversion produced a non-finite value",
                    ))
                }
            }
            ConstantValue::BigInt(value) => finite_number(value as f64, span),
            ConstantValue::String(value) => {
                let text = value.trim();
                let value = if text.is_empty() {
                    0.0
                } else {
                    parse_numeric_text(text, false).ok_or_else(|| {
                        ConstantEvaluationError::new(
                            span,
                            "annotation Number conversion requires a valid numeric String",
                        )
                    })?
                };
                finite_number(value, span)
            }
            ConstantValue::UnpairedString(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation Number conversion requires a valid numeric String",
            )),
            ConstantValue::Boolean(value) => Ok(ConstantValue::Number(f64::from(u8::from(value)))),
            ConstantValue::Null => Ok(ConstantValue::Number(0.0)),
            ConstantValue::Undefined => Err(ConstantEvaluationError::new(
                span,
                "annotation Number conversion of undefined is not a finite Number",
            )),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation Number conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
        ConstantConversion::String => constant_to_string(&value)
            .map(ConstantValue::from_utf16_string)
            .ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    format!(
                        "annotation String conversion does not accept `{}`",
                        value.category()
                    ),
                )
            }),
        ConstantConversion::Boolean => Ok(ConstantValue::Boolean(constant_is_truthy(&value))),
        ConstantConversion::BigInt => match value {
            ConstantValue::BigInt(value) => Ok(ConstantValue::BigInt(value)),
            ConstantValue::Boolean(value) => {
                Ok(ConstantValue::BigInt(i128::from(u8::from(value))))
            }
            ConstantValue::String(value) if value.trim().is_empty() => {
                Ok(ConstantValue::BigInt(0))
            }
            ConstantValue::String(value) => parse_bigint_text(&value, false)
                .map(ConstantValue::BigInt)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation BigInt conversion requires an integer String within the supported constant range",
                    )
                }),
            ConstantValue::UnpairedString(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation BigInt conversion requires an integer String within the supported constant range",
            )),
            ConstantValue::Number(value)
                if value.is_finite()
                    && value.fract() == 0.0
                    && value >= i128::MIN as f64
                    && value <= i128::MAX as f64 =>
            {
                Ok(ConstantValue::BigInt(value as i128))
            }
            ConstantValue::Number(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation BigInt conversion requires a finite integral Number",
            )),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation BigInt conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
    }
}

pub(crate) fn evaluate_constant_length(
    object: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let ConstantValue::Array(elements) = &object {
        return Ok(ConstantValue::Number(elements.len() as f64));
    }
    let Some(units) = object.string_units() else {
        return Err(ConstantEvaluationError::new(
            span,
            "length requires a constant String or array receiver",
        ));
    };
    Ok(ConstantValue::Number(units.count() as f64))
}

pub(crate) fn index_utf16_string(
    units: impl Iterator<Item = u16> + Clone,
    index: Option<f64>,
) -> Result<Utf16String, String> {
    let Some(index) =
        index.filter(|index| index.is_finite() && *index >= 0.0 && index.fract() == 0.0)
    else {
        return Err("string index must be a finite non-negative integer Number".to_owned());
    };
    let unit = units.clone().nth(index as usize).ok_or_else(|| {
        format!(
            "string index {index} is out of bounds; the string has {} UTF-16 code unit(s)",
            units.count()
        )
    })?;
    Ok(Utf16String(vec![unit]))
}

pub(crate) fn evaluate_constant_index(
    object: &ConstantValue,
    index: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let Some(units) = object.string_units() {
        let index = match index {
            ConstantValue::Number(index) => Some(*index),
            _ => None,
        };
        return index_utf16_string(units, index)
            .map(ConstantValue::from_utf16_string)
            .map_err(|message| ConstantEvaluationError::new(span, message));
    }
    let index = constant_index_value(index, span)?;
    match object {
        ConstantValue::Array(elements) => {
            elements.snapshot().get(index).cloned().ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation constant array index is out of bounds",
                )
            })
        }
        value => Err(ConstantEvaluationError::new(
            span,
            format!(
                "annotation constant indexing is not supported for `{}`",
                value.category()
            ),
        )),
    }
}

pub(crate) fn constant_index_value(
    index: &ConstantValue,
    span: Span,
) -> Result<usize, ConstantEvaluationError> {
    let ConstantValue::Number(index) = index else {
        return Err(ConstantEvaluationError::new(
            span,
            crate::evaluation::INVALID_ARRAY_INDEX,
        ));
    };
    crate::evaluation::array_index(*index)
        .map_err(|message| ConstantEvaluationError::new(span, message))
}

fn constant_matches_literal(value: &ConstantValue, literal: &TypeLiteral) -> bool {
    match (value, literal) {
        (ConstantValue::Number(value), TypeLiteral::Number(text)) => {
            parse_number_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::BigInt(value), TypeLiteral::BigInt(text)) => {
            parse_bigint_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::String(value), TypeLiteral::String(literal)) => value == &literal.value,
        (ConstantValue::Boolean(value), TypeLiteral::Boolean(literal)) => value == literal,
        (ConstantValue::Null, TypeLiteral::Null) => true,
        (ConstantValue::Undefined, TypeLiteral::Undefined) => true,
        _ => false,
    }
}

pub(crate) fn constant_matches_pattern_literal(
    value: &ConstantValue,
    literal: &PatternLiteral,
) -> bool {
    match (value, literal) {
        (ConstantValue::Number(value), PatternLiteral::Number(text)) => parse_number_literal(text)
            .is_some_and(|literal| *value == literal || (value.is_nan() && literal.is_nan())),
        (ConstantValue::BigInt(value), PatternLiteral::BigInt(text)) => {
            parse_bigint_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::String(value), PatternLiteral::String(literal)) => value == &literal.value,
        (ConstantValue::Boolean(value), PatternLiteral::Boolean(literal)) => value == literal,
        (ConstantValue::Null, PatternLiteral::Null)
        | (ConstantValue::Undefined, PatternLiteral::Undefined) => true,
        _ => false,
    }
}

pub(crate) fn push_cooked_utf16_quasi(result: &mut Utf16String, raw: &str) {
    cook_template_quasi_with(raw, |value| {
        if let Ok(unit) = u16::try_from(value) {
            result.0.push(unit);
        } else if let Some(character) = char::from_u32(value) {
            result
                .0
                .extend_from_slice(character.encode_utf16(&mut [0; 2]));
        }
    });
}

fn cook_template_quasi_with(raw: &str, mut push: impl FnMut(u32)) {
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            push(u32::from(character));
            continue;
        }
        let Some(escaped) = chars.next() else {
            break;
        };
        let character = match escaped {
            'b' => '\u{0008}',
            'f' => '\u{000C}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\u{000B}',
            '0' => '\0',
            '\n' | '\u{2028}' | '\u{2029}' => continue,
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                continue;
            }
            'x' | 'u' => {
                let digits: String = if escaped == 'u' && chars.peek() == Some(&'{') {
                    chars.next();
                    chars.by_ref().take_while(|digit| *digit != '}').collect()
                } else {
                    chars
                        .by_ref()
                        .take(if escaped == 'x' { 2 } else { 4 })
                        .collect()
                };
                if let Ok(value) = u32::from_str_radix(&digits, 16) {
                    push(value);
                }
                continue;
            }
            other => other,
        };
        push(u32::from(character));
    }
}

fn annotation_type_display(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            if arguments.is_empty() {
                name.name.clone()
            } else {
                format!(
                    "{}<{}>",
                    name.name,
                    arguments
                        .iter()
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            let name = name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Literal(literal) => match literal {
            TypeLiteral::String(value) => format!("{:?}", value.value),
            TypeLiteral::Number(value) | TypeLiteral::BigInt(value) => value.clone(),
            TypeLiteral::Boolean(value) => value.to_string(),
            TypeLiteral::Null => "null".to_owned(),
            TypeLiteral::Undefined => "undefined".to_owned(),
        },
        TypeNodeKind::Array(inner) => format!("{}[]", annotation_type_display(inner)),
        TypeNodeKind::Readonly(inner) => {
            format!("readonly {}", annotation_type_display(inner))
        }
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(annotation_type_display)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Optional(inner) => format!("{}?", annotation_type_display(inner)),
        TypeNodeKind::Rest(inner) => format!("...{}", annotation_type_display(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "{}{}: {}",
            name.name,
            if *optional { "?" } else { "" },
            annotation_type_display(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => {
            format!("({})", annotation_type_display(inner))
        }
        _ => "compile-time constant type".to_owned(),
    }
}

fn annotation_parameter_modifier_is_allowed(modifier: ParameterModifier) -> bool {
    matches!(
        modifier,
        ParameterModifier::Public
            | ParameterModifier::Private
            | ParameterModifier::Protected
            | ParameterModifier::Readonly
    )
}

fn is_allowed_annotation_primitive(name: &str) -> bool {
    matches!(
        name,
        "Number" | "String" | "Boolean" | "BigInt" | "null" | "undefined"
    )
}

fn is_array_type_name(name: &str) -> bool {
    matches!(name, "Array" | "ReadonlyArray")
}

fn is_builtin_constant_enum(name: &str) -> bool {
    matches!(
        name,
        "AnnotationTarget"
            | "EvaluationTarget"
            | "PlatformTarget"
            | "ArchitectureTarget"
            | "Ordering"
    )
}

fn is_ast_node_name(name: &str) -> bool {
    is_ast_node_type_name(name)
}

fn is_known_std_non_ast_type(name: &str) -> bool {
    matches!(
        name,
        "Union"
            | "Intersection"
            | "Optional"
            | "Nullable"
            | "Nullish"
            | "Constructor"
            | "InstanceType"
            | "ConstructorParameters"
            | "Awaited"
            | "AwaitedError"
            | "Awaitable"
            | "Iterator"
            | "Iterable"
            | "Generator"
            | "IteratorResult"
            | "ReadonlyArray"
            | "ReadonlyMap"
            | "ReadonlySet"
            | "Disposable"
            | "Cloneable"
            | "Hashable"
            | "TypeChecker"
            | "MacroContext"
    )
}

fn annotation_name(annotation: &Annotation) -> String {
    annotation
        .name
        .segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

pub(crate) fn default_expression_spans(statements: &[Statement]) -> Vec<Span> {
    fn visit(statement: &Statement, spans: &mut Vec<Span>) {
        if let StatementKind::Annotation(declaration) = &statement.kind {
            for parameter in declaration
                .constructor
                .iter()
                .flat_map(|ctor| &ctor.parameters)
            {
                spans.extend(parameter.default_value.iter().map(|expr| expr.span));
            }
        }
        for child in statement_child_statements(statement) {
            visit(child, spans);
        }
    }
    let mut spans = Vec::new();
    for statement in statements {
        visit(statement, &mut spans);
    }
    spans
}

fn statement_child_statements(statement: &Statement) -> Vec<&Statement> {
    let mut children = Vec::new();
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                children.push(inner.as_ref());
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        StatementKind::Function(function) => {
            children.extend(function.body.statements.iter());
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => {
                        children.extend(method.body.statements.iter());
                    }
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            children.extend(body.statements.iter());
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => {
                        children.extend(constructor.body.statements.iter());
                    }
                    ClassMemberKind::StaticBlock(block) => {
                        children.extend(block.body.statements.iter());
                    }
                    ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if let Some(body) = &method.body {
                        children.extend(body.statements.iter());
                    }
                }
            }
        }
        StatementKind::TypeAlias(_) => {}
        StatementKind::Namespace(namespace) => {
            children.extend(namespace.body.iter());
        }
        StatementKind::Macro(macro_declaration) => {
            children.extend(macro_declaration.body.statements.iter());
        }
        StatementKind::DeclareGlobal(declare_global) => {
            children.extend(declare_global.body.iter());
        }
        StatementKind::If(if_statement) => {
            children.push(&if_statement.then_branch);
            if let Some(else_branch) = &if_statement.else_branch {
                children.push(else_branch);
            }
        }
        StatementKind::While(while_statement) => {
            children.push(&while_statement.body);
        }
        StatementKind::DoWhile(do_while_statement) => {
            children.push(&do_while_statement.body);
        }
        StatementKind::For(for_statement) => {
            children.push(&for_statement.body);
        }
        StatementKind::ForIn(for_in_statement) => {
            children.push(&for_in_statement.body);
        }
        StatementKind::ForOf(for_of_statement) => {
            children.push(&for_of_statement.body);
        }
        StatementKind::Try(try_statement) => {
            children.extend(try_statement.body.statements.iter());
            for clause in &try_statement.catch_clauses {
                children.extend(clause.body.statements.iter());
            }
            if let Some(finally_body) = &try_statement.finally_body {
                children.extend(finally_body.statements.iter());
            }
        }
        StatementKind::Block(block) => {
            children.extend(block.statements.iter());
        }
        StatementKind::Import(_)
        | StatementKind::Enum(_)
        | StatementKind::Annotation(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
    children
}
