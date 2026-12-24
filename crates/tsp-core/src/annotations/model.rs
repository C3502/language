//! Annotations: model.

use super::*;

pub(super) const ANNOTATION_PARAMETER_TYPE_CODE: &str = "annotation-parameter-type";
pub(super) const ANNOTATION_CONSTRUCTOR_CODE: &str = "annotation-constructor";
pub(super) const MACRO_TARGET_TYPE_CODE: &str = "macro-target-type";
pub(super) const MACRO_RETURN_TYPE_CODE: &str = "macro-return-type";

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
    pub(super) fn from_name(name: &str) -> Option<Self> {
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

    pub(super) fn description(self) -> &'static str {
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
    pub(super) fn from_name(name: &str) -> Option<Self> {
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
    pub(super) default_value: Option<AnnotationDefault>,
    pub(crate) is_optional: bool,
    pub(crate) is_rest: bool,
}

#[derive(Debug, Clone)]
pub(super) enum AnnotationDefault {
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
    Evaluation,
    Platform,
    Architecture,
}

impl BuiltinMacro {
    pub(crate) fn std_declaration(name: &str) -> Option<Self> {
        stdlib::export("std", name).and_then(|export| Self::from_std_identity(export.identity))
    }

    pub(super) fn from_std_identity(identity: &str) -> Option<Self> {
        Some(match identity {
            "std:BuiltinMacro.Evaluation" => Self::Evaluation,
            "std:BuiltinMacro.Platform" => Self::Platform,
            "std:BuiltinMacro.Architecture" => Self::Architecture,
            _ => return None,
        })
    }

    pub(super) fn display_name(self) -> &'static str {
        match self {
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
    pub(super) fn from_std_identity(identity: &str) -> Option<Self> {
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
    AnnotationRetention,
    EvaluationTarget,
    PlatformTarget,
    ArchitectureTarget,
}

impl StdEnum {
    pub(crate) fn from_std_export(name: &str) -> Option<Self> {
        Some(match name {
            "AnnotationTarget" => Self::AnnotationTarget,
            "AnnotationRetention" => Self::AnnotationRetention,
            "EvaluationTarget" => Self::EvaluationTarget,
            "PlatformTarget" => Self::PlatformTarget,
            "ArchitectureTarget" => Self::ArchitectureTarget,
            _ => return None,
        })
    }

    pub(super) fn display_name(self) -> &'static str {
        match self {
            Self::AnnotationTarget => "AnnotationTarget",
            Self::AnnotationRetention => "AnnotationRetention",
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
    pub(super) fn resolve_member(&self, name: &str) -> AnnotationSymbol {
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
pub(super) enum ConstantImport {
    Prelude(&'static str),
    StdNamespace,
    ProjectNamespace(HashMap<String, Self>),
    Other,
}

impl ConstantImport {
    pub(super) fn from_linked_export(export: &LinkedExport) -> Option<Self> {
        if let LinkedValue::Class { canonical, .. } = export.value.as_ref()? {
            if let Some(name) = crate::project::std_prelude_class_name(canonical) {
                return Some(Self::Prelude(name));
            }
        }
        Some(Self::from_linked_namespace(
            &export.namespace.as_ref()?.members,
        ))
    }

    pub(super) fn from_linked_namespace(
        exports: &std::collections::BTreeMap<String, LinkedExport>,
    ) -> Self {
        Self::ProjectNamespace(
            exports
                .iter()
                .filter_map(|(name, export)| {
                    Some((name.clone(), Self::from_linked_export(export)?))
                })
                .collect(),
        )
    }

    pub(super) fn resolve(&self, members: &[&str]) -> Option<&'static str> {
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

pub(super) fn std_prelude_value(name: &str) -> Option<&'static str> {
    if !stdlib::PRELUDE_VALUES.contains(&name) {
        return None;
    }
    let module = crate::project::standard_declaration_module("std")?;
    let LinkedValue::Class { canonical, .. } = module.exports.get(name)?.value.as_ref()? else {
        return None;
    };
    crate::project::std_prelude_class_name(canonical)
}

pub(super) fn callee_path<'a>(
    callee: &'a Expression,
    members: &mut Vec<&'a str>,
) -> Option<&'a Identifier> {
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
