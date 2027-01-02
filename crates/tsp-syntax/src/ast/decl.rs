//! Module item and declaration AST nodes (grammar.ebnf 4.2–4.4).
//!
//! Imports, exports, the nine declaration forms, enum bodies, and class and
//! interface members. Constant and tagged enum members are kept in distinct
//! `EnumBody` variants so mixed enums cannot be represented.
use super::expr::Expr;
use super::stmt::{BlockStmt, Statement};
use super::ty::{TypeBlock, TypeNode, TypeReference};
use super::{AccessModifier, Annotation, Ident, Parameter, QualifiedName, TypeParameter};
use tsp_diagnostics::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_type_only: bool,
    pub clause: Option<ImportClause>,
    pub source: String,
    /// Exact span of the module specifier string literal token, when present.
    pub source_span: Option<Span>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportClause {
    pub default: Option<Ident>,
    pub namespace: Option<Ident>,
    pub named: Option<Vec<ImportSpecifier>>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSpecifier {
    pub is_type_only: bool,
    pub name: Ident,
    pub alias: Option<Ident>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_type_only: bool,
    pub kind: ExportKind,
    /// Exact span of the `from` module specifier string literal token, when present.
    pub source_span: Option<Span>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportKind {
    Named(Vec<ExportSpecifier>, Option<String>), // specifiers, optional "from" source
    All(Option<Ident>, String),                  // optional alias, "from" source
}
/// Export specifiers share the exact shape of [`ImportSpecifier`].
pub type ExportSpecifier = ImportSpecifier;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDefaultDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_type_only: bool,
    pub expr: Expr,
    pub span: Span,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ExportModifier {
    None,
    Export,
    ExportDefault,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    Class(ClassDeclaration),
    Interface(InterfaceDeclaration),
    Effect(EffectDeclaration),
    Enum(EnumDeclaration),
    TypeBlock(TypeDeclaration),
    Function(FunctionDeclaration),
    Namespace(NamespaceDeclaration),
    Annotation(AnnotationDeclaration),
    Macro(MacroDeclaration),
    DeclareGlobal(DeclareGlobalDeclaration),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDeclaration {
    pub annotations: Vec<Annotation>,
    pub export: ExportModifier,
    pub is_abstract: bool,
    pub name: Option<Ident>,
    pub type_params: Vec<TypeParameter>,
    pub extends: Option<TypeReference>,
    pub implements: Vec<TypeNode>,
    pub members: Vec<ClassMember>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub extends: Vec<TypeNode>,
    pub members: Vec<InterfaceMember>,
    pub span: Span,
}
/// `effect` contextual declaration (grammar.ebnf `EffectDeclaration`).
///
/// An effect declares a set of abstract synchronous operations that can be
/// handled by dual-parameter `catch (Eff.op(...), resume)` clauses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub extends: Vec<TypeReference>,
    pub operations: Vec<EffectOperation>,
    pub span: Span,
}

/// One abstract operation signature inside an `effect` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectOperation {
    pub annotations: Vec<Annotation>,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub params: Vec<Parameter>,
    pub return_type: TypeNode,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub body: EnumBody,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnumBody {
    Constant(Vec<ConstantEnumMember>),
    Tagged(Vec<TaggedEnumMember>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantEnumMember {
    pub name: Ident,
    pub value: Option<EnumConstantValue>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnumConstantValue {
    Int { negative: bool, raw: String },
    String(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaggedEnumMember {
    pub name: Ident,
    pub params: Vec<Parameter>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub ty: Option<TypeNode>,
    pub block: TypeBlock,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDeclaration {
    pub annotations: Vec<Annotation>,
    pub export: ExportModifier,
    pub is_async: bool,
    pub is_generator: bool,
    pub name: Option<Ident>,
    pub type_params: Vec<TypeParameter>,
    pub params: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    /// Escaping effect row declared after the return type (`(): R with E`).
    pub with_effects: Vec<TypeNode>,
    pub body: Option<BlockStmt>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: QualifiedName,
    pub items: Vec<NamespaceItem>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamespaceItem {
    Import(ImportDeclaration),
    Export(ExportDeclaration),
    Statement(Statement),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub name: Ident,
    pub constructor_params: Option<Vec<Parameter>>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroDeclaration {
    pub annotations: Vec<Annotation>,
    pub is_export: bool,
    pub is_async: bool,
    pub name: Ident,
    pub type_params: Vec<TypeParameter>,
    pub params: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: Option<BlockStmt>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclareGlobalDeclaration {
    pub statements: Vec<Statement>,
    pub span: Span,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassMember {
    Field {
        annotations: Vec<Annotation>,
        access: Option<AccessModifier>,
        is_static: bool,
        is_abstract: bool,
        is_readonly: bool,
        name: Ident,
        is_optional: bool,
        ty: Option<TypeNode>,
        default: Option<Expr>,
        span: Span,
    },
    Method {
        annotations: Vec<Annotation>,
        access: Option<AccessModifier>,
        is_static: bool,
        is_abstract: bool,
        is_async: bool,
        is_generator: bool,
        name: Ident,
        is_optional: bool,
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
        return_type: Option<TypeNode>,
        with_effects: Vec<TypeNode>,
        body: Option<BlockStmt>,
        span: Span,
    },
    Getter {
        annotations: Vec<Annotation>,
        access: Option<AccessModifier>,
        is_static: bool,
        is_abstract: bool,
        name: Ident,
        return_type: Option<TypeNode>,
        body: Option<BlockStmt>,
        span: Span,
    },
    Setter {
        annotations: Vec<Annotation>,
        access: Option<AccessModifier>,
        is_static: bool,
        is_abstract: bool,
        name: Ident,
        param: Box<Parameter>,
        body: Option<BlockStmt>,
        span: Span,
    },
    Constructor {
        annotations: Vec<Annotation>,
        access: Option<AccessModifier>,
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
        body: Option<BlockStmt>,
        span: Span,
    },
    StaticBlock {
        body: BlockStmt,
        span: Span,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterfaceMember {
    Field {
        annotations: Vec<Annotation>,
        is_readonly: bool,
        name: Ident,
        is_optional: bool,
        ty: TypeNode,
        span: Span,
    },
    Method {
        annotations: Vec<Annotation>,
        is_default: bool,
        name: Ident,
        is_optional: bool,
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
        return_type: Option<TypeNode>,
        with_effects: Vec<TypeNode>,
        body: Option<BlockStmt>,
        span: Span,
    },
    Getter {
        annotations: Vec<Annotation>,
        is_default: bool,
        name: Ident,
        return_type: Option<TypeNode>,
        body: Option<BlockStmt>,
        span: Span,
    },
    Setter {
        annotations: Vec<Annotation>,
        is_default: bool,
        name: Ident,
        param: Box<Parameter>,
        body: Option<BlockStmt>,
        span: Span,
    },
    CallSignature {
        annotations: Vec<Annotation>,
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
        return_type: Option<TypeNode>,
        with_effects: Vec<TypeNode>,
        span: Span,
    },
    ConstructSignature {
        annotations: Vec<Annotation>,
        type_params: Vec<TypeParameter>,
        params: Vec<Parameter>,
        return_type: Option<TypeNode>,
        span: Span,
    },
}
