//! Resolver support: 绑定与声明模型：BindingKind、TypeBinding、命名空间绑定和类型元数。

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BindingKind {
    Let,
    Const,
    Function,
    Class,
    Enum,
    Namespace,
    Annotation,
    Macro,
    Parameter,
    Import,
}

impl BindingKind {
    pub(super) fn is_assignable(self) -> bool {
        matches!(self, Self::Let | Self::Parameter)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Binding {
    pub(super) kind: BindingKind,
    pub(super) span: Span,
    pub(super) initialized: bool,
    pub(super) scope_id: usize,
    pub(super) type_id: Option<usize>,
    pub(super) constructible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeBindingKind {
    Class,
    Interface,
    Enum,
    TypeAlias,
    Namespace,
    Annotation,
    Import,
}

#[derive(Debug, Clone)]
pub(super) struct TypeBinding {
    pub(super) span: Span,
    pub(super) kind: TypeBindingKind,
    pub(super) arity: Option<TypeArity>,
    pub(super) canonical: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct UnresolvedTypeReference {
    pub(super) declaration: Span,
    pub(super) name: String,
    pub(super) arguments: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(super) enum NamespaceValueDeclaration {
    Function(Vec<CallableContract>),
    Class {
        canonical: String,
    },
    Enum {
        canonical: String,
    },
    Variable {
        type_node: Option<TypeNode>,
        initializer: Option<Expression>,
    },
    Export {
        namespace: String,
        name: String,
    },
    Expression(Expression),
}

#[derive(Debug, Clone)]
pub(super) struct QualifiedValue {
    pub(super) kind: BindingKind,
    pub(super) namespace: bool,
    pub(super) constructible: bool,
    pub(super) span: Span,
    pub(super) declaration: Option<NamespaceValueDeclaration>,
    pub(super) type_id: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NamespaceBlock {
    pub(super) path: String,
    pub(super) private_path: String,
    pub(super) enclosing_scope_id: usize,
    pub(super) parent: Option<Rc<NamespaceBlock>>,
}

#[derive(Debug, Clone)]
pub(super) struct NamespaceDeclarationBinding {
    pub(super) root: String,
    pub(super) block: NamespaceBlock,
}

#[derive(Debug, Clone)]
pub(super) struct StdNamespaceImport {
    pub(super) specifier: String,
    pub(super) exports: &'static [stdlib::StdExport],
    pub(super) has_value: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TypeArity {
    pub(super) required: usize,
    pub(super) total: usize,
}

impl TypeArity {
    pub(super) fn accepts(self, arguments: usize) -> bool {
        self.required <= arguments && arguments <= self.total
    }
}

pub(super) fn linked_type_arity(ty: &LinkedType) -> Option<TypeArity> {
    ty.arity()
        .map(|(required, total)| TypeArity { required, total })
}

pub(super) fn export_span(export: &LinkedExport) -> Span {
    match &export.value {
        Some(LinkedValue::Functions(functions)) => functions
            .first()
            .map_or_else(|| Span::empty(0), |function| function.name.span),
        Some(LinkedValue::Class { declaration, .. }) => declaration.name.span,
        Some(LinkedValue::Enum { declaration, .. }) => declaration.name.span,
        Some(LinkedValue::Annotation(annotation)) => annotation.declaration.name.span,
        Some(LinkedValue::Macro(macro_declaration)) => macro_declaration.name.span,
        Some(LinkedValue::Variable {
            type_node,
            initializer,
            ..
        }) => type_node
            .as_ref()
            .map(|type_node| type_node.span)
            .or_else(|| initializer.as_ref().map(|expression| expression.span))
            .unwrap_or_else(|| Span::empty(0)),
        Some(LinkedValue::Expression(expression)) => expression.span,
        Some(LinkedValue::Namespace) | None => match &export.ty {
            Some(LinkedType::Annotation { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Class { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Interface { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Enum { declaration, .. }) => declaration.name.span,
            Some(LinkedType::TypeAlias { declaration, .. }) => declaration.name.span,
            Some(LinkedType::Namespace(_)) | None => Span::empty(0),
        },
    }
}

pub(super) fn type_declarations_merge(
    existing: TypeBindingKind,
    incoming: TypeBindingKind,
) -> bool {
    matches!(
        (existing, incoming),
        (TypeBindingKind::Interface, TypeBindingKind::Interface)
            | (TypeBindingKind::Class, TypeBindingKind::Interface)
            | (TypeBindingKind::Interface, TypeBindingKind::Class)
            | (TypeBindingKind::Namespace, TypeBindingKind::Namespace)
            | (TypeBindingKind::Namespace, TypeBindingKind::Class)
            | (TypeBindingKind::Class, TypeBindingKind::Namespace)
            | (TypeBindingKind::Namespace, TypeBindingKind::Interface)
            | (TypeBindingKind::Interface, TypeBindingKind::Namespace)
            | (TypeBindingKind::Annotation, TypeBindingKind::Annotation)
            | (TypeBindingKind::Namespace, TypeBindingKind::Enum)
            | (TypeBindingKind::Enum, TypeBindingKind::Namespace)
    )
}

pub(super) fn value_declarations_merge(existing: BindingKind, incoming: BindingKind) -> bool {
    matches!(
        (existing, incoming),
        (BindingKind::Function, BindingKind::Function)
            | (
                BindingKind::Namespace,
                BindingKind::Namespace
                    | BindingKind::Class
                    | BindingKind::Function
                    | BindingKind::Enum
            )
            | (
                BindingKind::Class | BindingKind::Function | BindingKind::Enum,
                BindingKind::Namespace
            )
    )
}

pub(super) fn namespace_value_kinds_conflict(existing: BindingKind, incoming: BindingKind) -> bool {
    if existing == incoming {
        return !matches!(existing, BindingKind::Function | BindingKind::Namespace);
    }
    !value_declarations_merge(existing, incoming)
}

pub(super) fn binding_kind_label(kind: BindingKind) -> &'static str {
    match kind {
        BindingKind::Let => "let",
        BindingKind::Const => "const",
        BindingKind::Function => "function",
        BindingKind::Class => "class",
        BindingKind::Enum => "enum",
        BindingKind::Namespace => "namespace",
        BindingKind::Annotation => "annotation",
        BindingKind::Macro => "macro",
        BindingKind::Parameter => "parameter",
        BindingKind::Import => "import",
    }
}
