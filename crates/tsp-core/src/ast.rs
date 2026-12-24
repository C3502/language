use crate::span::Span;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) const AST_API_TYPE_NAMES: &[&str] = &[
    "Diagnostic",
    "DiagnosticSeverity",
    "SourcePosition",
    "Type",
    "TypeChecker",
    "MacroContext",
    "AccessModifier",
    "VariableKind",
    "UnaryOperator",
    "UpdateOperator",
    "BinaryOperator",
    "AssignmentOperator",
    "KeywordTypeKind",
    "FloatConstantKind",
];

pub(crate) const AST_NODE_TYPE_NAMES: &[&str] = &[
    "Node",
    "Statement",
    "Declaration",
    "Identifier",
    "QualifiedName",
    "Interpolation",
    "Annotation",
    "Parameter",
    "TypeParameter",
    "SourceFile",
    "ClassDeclaration",
    "InterfaceDeclaration",
    "EnumDeclaration",
    "EnumMember",
    "TypeDeclaration",
    "FunctionDeclaration",
    "NamespaceDeclaration",
    "AnnotationDeclaration",
    "MacroDeclaration",
    "DeclareGlobalDeclaration",
    "ImportDeclaration",
    "ImportSpecifier",
    "ExportDeclaration",
    "ExportSpecifier",
    "ExportDefaultDeclaration",
    "ClassMember",
    "ClassFieldDeclaration",
    "ClassMethodDeclaration",
    "ClassGetterDeclaration",
    "ClassSetterDeclaration",
    "ClassConstructorDeclaration",
    "StaticBlockDeclaration",
    "InterfaceMember",
    "InterfaceFieldDeclaration",
    "InterfaceMethodDeclaration",
    "InterfaceGetterDeclaration",
    "InterfaceSetterDeclaration",
    "InterfaceCallSignature",
    "InterfaceConstructSignature",
    "BlockStatement",
    "VariableStatement",
    "TypeStatement",
    "IfStatement",
    "IterationStatement",
    "WhileStatement",
    "DoWhileStatement",
    "ForStatement",
    "ForInStatement",
    "ForOfStatement",
    "ReturnStatement",
    "BreakStatement",
    "ContinueStatement",
    "TryStatement",
    "CatchClause",
    "ExpressionStatement",
    "Expression",
    "Literal",
    "IntLiteral",
    "StringLiteral",
    "BooleanLiteral",
    "FloatLiteral",
    "RegExpLiteral",
    "NullLiteral",
    "UndefinedLiteral",
    "ArrayLiteral",
    "TemplateLiteral",
    "SpreadExpression",
    "ThisExpression",
    "SuperExpression",
    "ParenthesizedExpression",
    "UnaryExpression",
    "UpdateExpression",
    "BinaryExpression",
    "AssignmentExpression",
    "ConditionalExpression",
    "InstanceOfExpression",
    "AsExpression",
    "MemberExpression",
    "IndexExpression",
    "CallExpression",
    "ArrowFunctionExpression",
    "GeneratorFunctionExpression",
    "MatchExpression",
    "MatchArm",
    "AwaitExpression",
    "YieldExpression",
    "ImportExpression",
    "QuoteExpression",
    "TypeNode",
    "TypeReference",
    "UnionType",
    "IntersectionType",
    "ArrayType",
    "TupleElement",
    "TupleType",
    "LiteralType",
    "KeywordType",
    "TypeQuery",
    "IndexedAccessType",
    "InferType",
    "TypeMatch",
    "TypeMatchArm",
    "ConditionalType",
    "ParenthesizedType",
    "Pattern",
    "BindingPattern",
    "IdentifierPattern",
    "WildcardPattern",
    "LiteralPattern",
    "FloatConstantPattern",
    "TypePattern",
    "OrPattern",
    "ArrayPattern",
    "EnumPattern",
];

pub(crate) const AST_READONLY_NODE_TYPE_NAMES: &[&str] = &[
    "ReadonlyNode",
    "ReadonlySourceFile",
    "ReadonlyIdentifier",
    "ReadonlyQualifiedName",
    "ReadonlyInterpolation",
    "ReadonlyAnnotation",
    "ReadonlyParameter",
    "ReadonlyTypeParameter",
    "ReadonlyStatement",
    "ReadonlyDeclaration",
    "ReadonlyClassDeclaration",
    "ReadonlyInterfaceDeclaration",
    "ReadonlyEnumDeclaration",
    "ReadonlyEnumMember",
    "ReadonlyTypeDeclaration",
    "ReadonlyFunctionDeclaration",
    "ReadonlyNamespaceDeclaration",
    "ReadonlyAnnotationDeclaration",
    "ReadonlyMacroDeclaration",
    "ReadonlyDeclareGlobalDeclaration",
    "ReadonlyImportDeclaration",
    "ReadonlyImportSpecifier",
    "ReadonlyExportDeclaration",
    "ReadonlyExportSpecifier",
    "ReadonlyExportDefaultDeclaration",
    "ReadonlyClassMember",
    "ReadonlyClassFieldDeclaration",
    "ReadonlyClassMethodDeclaration",
    "ReadonlyClassGetterDeclaration",
    "ReadonlyClassSetterDeclaration",
    "ReadonlyClassConstructorDeclaration",
    "ReadonlyStaticBlockDeclaration",
    "ReadonlyInterfaceMember",
    "ReadonlyInterfaceFieldDeclaration",
    "ReadonlyInterfaceMethodDeclaration",
    "ReadonlyInterfaceGetterDeclaration",
    "ReadonlyInterfaceSetterDeclaration",
    "ReadonlyInterfaceCallSignature",
    "ReadonlyInterfaceConstructSignature",
    "ReadonlyBlockStatement",
    "ReadonlyVariableStatement",
    "ReadonlyTypeStatement",
    "ReadonlyIfStatement",
    "ReadonlyIterationStatement",
    "ReadonlyWhileStatement",
    "ReadonlyDoWhileStatement",
    "ReadonlyForStatement",
    "ReadonlyForInStatement",
    "ReadonlyForOfStatement",
    "ReadonlyReturnStatement",
    "ReadonlyBreakStatement",
    "ReadonlyContinueStatement",
    "ReadonlyTryStatement",
    "ReadonlyCatchClause",
    "ReadonlyExpressionStatement",
    "ReadonlyExpression",
    "ReadonlyLiteral",
    "ReadonlyIntLiteral",
    "ReadonlyStringLiteral",
    "ReadonlyBooleanLiteral",
    "ReadonlyFloatLiteral",
    "ReadonlyRegExpLiteral",
    "ReadonlyNullLiteral",
    "ReadonlyUndefinedLiteral",
    "ReadonlyArrayLiteral",
    "ReadonlyTemplateLiteral",
    "ReadonlySpreadExpression",
    "ReadonlyThisExpression",
    "ReadonlySuperExpression",
    "ReadonlyParenthesizedExpression",
    "ReadonlyUnaryExpression",
    "ReadonlyUpdateExpression",
    "ReadonlyBinaryExpression",
    "ReadonlyAssignmentExpression",
    "ReadonlyConditionalExpression",
    "ReadonlyInstanceOfExpression",
    "ReadonlyAsExpression",
    "ReadonlyMemberExpression",
    "ReadonlyIndexExpression",
    "ReadonlyCallExpression",
    "ReadonlyArrowFunctionExpression",
    "ReadonlyGeneratorFunctionExpression",
    "ReadonlyMatchExpression",
    "ReadonlyMatchArm",
    "ReadonlyAwaitExpression",
    "ReadonlyYieldExpression",
    "ReadonlyImportExpression",
    "ReadonlyQuoteExpression",
    "ReadonlyTypeNode",
    "ReadonlyTypeReference",
    "ReadonlyUnionType",
    "ReadonlyIntersectionType",
    "ReadonlyArrayType",
    "ReadonlyTupleElement",
    "ReadonlyTupleType",
    "ReadonlyLiteralType",
    "ReadonlyKeywordType",
    "ReadonlyTypeQuery",
    "ReadonlyIndexedAccessType",
    "ReadonlyInferType",
    "ReadonlyTypeMatch",
    "ReadonlyTypeMatchArm",
    "ReadonlyConditionalType",
    "ReadonlyParenthesizedType",
    "ReadonlyPattern",
    "ReadonlyBindingPattern",
    "ReadonlyIdentifierPattern",
    "ReadonlyWildcardPattern",
    "ReadonlyLiteralPattern",
    "ReadonlyFloatConstantPattern",
    "ReadonlyTypePattern",
    "ReadonlyOrPattern",
    "ReadonlyArrayPattern",
    "ReadonlyEnumPattern",
];

pub(crate) fn is_ast_readonly_node_type_name(name: &str) -> bool {
    AST_READONLY_NODE_TYPE_NAMES.contains(&name)
}

pub(crate) fn is_ast_node_type_name(name: &str) -> bool {
    AST_NODE_TYPE_NAMES.contains(&name) || AST_READONLY_NODE_TYPE_NAMES.contains(&name)
}

pub(crate) fn is_ast_type_name(name: &str) -> bool {
    is_ast_node_type_name(name) || AST_API_TYPE_NAMES.contains(&name)
}

/// Canonical syntax category for a concrete macro AST node.
///
/// The public `std/ast` `SyntaxKind` surface is intentionally opaque in
/// v0.1.59. Internally this wrapper reuses the canonical node-category catalog
/// rather than introducing a second taxonomy or treating semantic `Type` as a
/// syntax category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SyntaxKind(&'static str);

impl SyntaxKind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        AST_NODE_TYPE_NAMES
            .iter()
            .copied()
            .find(|candidate| *candidate == name)
            .map(Self)
    }

    pub(crate) const fn as_str(self) -> &'static str {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub span: Span,
    pub statements: Vec<Statement>,
    pub kind: SourceFileKind,
    pub ambient_spans: Vec<Span>,
    pub(crate) quote_modules: BTreeSet<QuoteModule>,
}

impl SourceFile {
    pub fn new(
        span: Span,
        statements: Vec<Statement>,
        kind: SourceFileKind,
        ambient_spans: Vec<Span>,
    ) -> Self {
        Self {
            span,
            statements,
            kind,
            ambient_spans,
            quote_modules: BTreeSet::new(),
        }
    }

    pub fn is_declaration_file(&self) -> bool {
        self.kind.is_declaration()
    }

    pub(crate) fn is_standard_library(&self) -> bool {
        self.kind == SourceFileKind::StandardLibrary
    }

    pub fn is_ambient_span(&self, span: Span) -> bool {
        self.kind.is_declaration()
            || self
                .ambient_spans
                .iter()
                .any(|ambient| ambient.start == span.start && ambient.end == span.end)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceFileKind {
    #[default]
    Source,
    Declaration,
    StandardLibrary,
}

impl SourceFileKind {
    pub(crate) const fn is_declaration(self) -> bool {
        matches!(self, Self::Declaration | Self::StandardLibrary)
    }

    pub fn detect(path: impl AsRef<std::path::Path>) -> Self {
        let path = path.as_ref();
        if Self::is_standard_library_index(path) {
            return Self::StandardLibrary;
        }
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(".d.tsp"))
        {
            Self::Declaration
        } else {
            Self::Source
        }
    }

    pub(crate) fn is_standard_library_index(path: &std::path::Path) -> bool {
        path.file_name().is_some_and(|name| name == "index.d.tsp")
            && path
                .parent()
                .and_then(|parent| parent.file_name())
                .is_some_and(|name| name == "std")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub span: Span,
    pub kind: StatementKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatementKind {
    Import(ImportDeclaration),
    Export(ExportDeclaration),
    Function(FunctionDeclaration),
    Class(ClassDeclaration),
    Enum(EnumDeclaration),
    Interface(InterfaceDeclaration),
    TypeAlias(TypeAliasDeclaration),
    Namespace(NamespaceDeclaration),
    Annotation(AnnotationDeclaration),
    Macro(MacroDeclaration),
    DeclareGlobal(DeclareGlobalDeclaration),
    Variable(VariableStatement),
    Return(ReturnStatement),
    If(IfStatement),
    While(WhileStatement),
    DoWhile(DoWhileStatement),
    For(ForStatement),
    ForIn(ForInStatement),
    ForOf(ForOfStatement),
    Break(BreakStatement),
    Continue(ContinueStatement),
    Try(TryStatement),
    Using(UsingStatement),
    Block(BlockStatement),
    Expression(ExpressionStatement),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identifier {
    pub span: Span,
    pub name: String,
    pub(crate) quote_origin: Option<Arc<QuoteOrigin>>,
}

impl Identifier {
    pub fn new(span: Span, name: impl Into<String>) -> Self {
        Self {
            span,
            name: name.into(),
            quote_origin: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum QuoteModule {
    Local,
    Prelude,
    Linked(PathBuf),
    Unlinked(String),
    CompileTimeOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuoteOrigin {
    pub(crate) module: QuoteModule,
    pub(crate) invocation: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringLiteral {
    pub span: Span,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingPattern {
    Identifier(Identifier),
    Array(ArrayBindingPattern),
}

impl BindingPattern {
    pub fn span(&self) -> Span {
        match self {
            Self::Identifier(identifier) => identifier.span,
            Self::Array(pattern) => pattern.span,
        }
    }

    pub fn as_identifier(&self) -> Option<&Identifier> {
        match self {
            Self::Identifier(identifier) => Some(identifier),
            Self::Array(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayBindingPattern {
    pub span: Span,
    pub elements: Vec<ArrayBindingElement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayBindingElement {
    Binding {
        span: Span,
        pattern: BindingPattern,
        default_value: Option<Expression>,
    },
    Hole(Span),
    Rest(BindingRestElement),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRestElement {
    pub span: Span,
    pub pattern: Box<BindingPattern>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub is_type_only: bool,
    pub default_import: Option<Identifier>,
    pub namespace_import: Option<Identifier>,
    pub named_imports: Vec<ImportSpecifier>,
    pub source: StringLiteral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSpecifier {
    pub span: Span,
    pub is_type_only: bool,
    pub imported: ModuleExportName,
    pub local: Option<Identifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDeclaration {
    pub span: Span,
    pub kind: ExportKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportKind {
    Declaration(Box<Statement>),
    DefaultDeclaration(Box<Statement>),
    DefaultExpression(Expression),
    Named {
        is_type_only: bool,
        specifiers: Vec<ExportSpecifier>,
        source: Option<StringLiteral>,
    },
    All {
        is_type_only: bool,
        namespace: Option<ModuleExportName>,
        source: StringLiteral,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSpecifier {
    pub span: Span,
    pub is_type_only: bool,
    pub local: ModuleExportName,
    pub exported: Option<ModuleExportName>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleExportName {
    Identifier(Identifier),
    String(StringLiteral),
}

impl ModuleExportName {
    pub fn span(&self) -> Span {
        match self {
            Self::Identifier(identifier) => identifier.span,
            Self::String(string) => string.span,
        }
    }

    pub fn as_identifier(&self) -> Option<&Identifier> {
        match self {
            Self::Identifier(identifier) => Some(identifier),
            Self::String(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: BlockStatement,
    pub is_async: bool,
    pub is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeParameter {
    pub span: Span,
    pub name: Identifier,
    pub constraint: Option<TypeNode>,
    pub default: Option<TypeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub pattern: BindingPattern,
    pub type_node: Option<TypeNode>,
    pub default_value: Option<Expression>,
    pub is_rest: bool,
    pub optional: bool,
    pub modifiers: Vec<ParameterModifier>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterModifier {
    Public,
    Private,
    Protected,
    Readonly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub is_abstract: bool,
    pub type_parameters: Vec<TypeParameter>,
    pub extends: Option<ClassHeritage>,
    pub implements: Vec<TypeNode>,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassHeritage {
    Type(TypeNode),
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMember {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub kind: ClassMemberKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassMemberKind {
    Field(ClassFieldDeclaration),
    Method(ClassMethodDeclaration),
    Getter(ClassAccessorDeclaration),
    Setter(ClassAccessorDeclaration),
    Constructor(ClassConstructorDeclaration),
    IndexSignature(IndexSignatureDeclaration),
    StaticBlock(ClassStaticBlockDeclaration),
}

impl ClassMemberKind {
    pub(crate) fn computed_name(&self) -> Option<&Expression> {
        let name = match self {
            Self::Field(field) => &field.name,
            Self::Method(method) => &method.name,
            Self::Getter(accessor) | Self::Setter(accessor) => &accessor.name,
            Self::Constructor(_) | Self::IndexSignature(_) | Self::StaticBlock(_) => return None,
        };
        match name {
            MemberName::Computed(expression) => Some(expression),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemberModifiers {
    pub access: Option<AccessModifier>,
    pub is_static: bool,
    pub is_readonly: bool,
    pub is_abstract: bool,
    pub is_override: bool,
}

impl MemberModifiers {
    pub fn is_empty(&self) -> bool {
        self.access.is_none()
            && !self.is_static
            && !self.is_readonly
            && !self.is_abstract
            && !self.is_override
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberName {
    Identifier(Identifier),
    String(StringLiteral),
    Number { span: Span, text: String },
    Computed(Box<Expression>),
}

impl MemberName {
    pub fn span(&self) -> Span {
        match self {
            Self::Identifier(identifier) => identifier.span,
            Self::String(string) => string.span,
            Self::Number { span, .. } => *span,
            Self::Computed(expression) => expression.span,
        }
    }

    pub fn as_identifier(&self) -> Option<&Identifier> {
        match self {
            Self::Identifier(identifier) => Some(identifier),
            Self::String(_) | Self::Number { .. } | Self::Computed(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessModifier {
    Public,
    Private,
    Protected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassFieldDeclaration {
    pub span: Span,
    pub modifiers: MemberModifiers,
    pub name: MemberName,
    pub optional: bool,
    pub type_node: Option<TypeNode>,
    pub initializer: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMethodDeclaration {
    pub span: Span,
    pub modifiers: MemberModifiers,
    pub name: MemberName,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: BlockStatement,
    pub is_async: bool,
    pub is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassAccessorDeclaration {
    pub span: Span,
    pub modifiers: MemberModifiers,
    pub name: MemberName,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: Option<BlockStatement>,
    pub is_async: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassConstructorDeclaration {
    pub span: Span,
    pub modifiers: MemberModifiers,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub body: BlockStatement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSignatureDeclaration {
    pub span: Span,
    pub readonly: bool,
    pub parameter_name: Identifier,
    pub parameter_type: TypeNode,
    pub type_node: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassStaticBlockDeclaration {
    pub span: Span,
    pub body: BlockStatement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub type_parameters: Vec<TypeParameter>,
    pub members: Vec<EnumMember>,
}

impl EnumDeclaration {
    pub fn value_members(&self) -> impl Iterator<Item = &EnumMember> {
        self.members.iter()
    }

    /// Classifies enum members as constant, tagged, mixed, or empty.
    pub fn category(&self) -> EnumCategory {
        let Some(first) = self.members.first() else {
            return EnumCategory::Empty;
        };
        let form = first.form();
        if !self.members.iter().all(|member| member.form() == form) {
            return EnumCategory::Mixed;
        }
        match form {
            EnumMemberForm::Constant => EnumCategory::Constant,
            EnumMemberForm::Tagged => EnumCategory::Tagged,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnumCategory {
    Constant,
    Tagged,
    Mixed,
    #[default]
    Empty,
}

impl EnumCategory {
    pub(crate) fn has_value(self) -> bool {
        matches!(self, Self::Constant | Self::Tagged | Self::Empty)
    }

    pub(crate) fn diagnostic(self) -> Option<&'static str> {
        match self {
            Self::Mixed => Some(
                "tagged enum members cannot be mixed with constant enum members in one declaration",
            ),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumMember {
    pub span: Span,
    pub name: Identifier,
    pub fields: Option<Vec<EnumMemberField>>,
    pub initializer: Option<Expression>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnumMemberForm {
    Constant,
    Tagged,
}

impl EnumMember {
    pub fn form(&self) -> EnumMemberForm {
        if self.fields.is_some() {
            EnumMemberForm::Tagged
        } else {
            EnumMemberForm::Constant
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumMemberField {
    pub span: Span,
    pub name: Identifier,
    pub type_node: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub span: Span,
    pub name: EntityName,
    pub arguments: Vec<AnnotationArgument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationArgument {
    Expression(Expression),
    Type(TypeNode),
    Spread(SpreadElement),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub type_parameters: Vec<TypeParameter>,
    pub extends: Vec<TypeNode>,
    pub members: Vec<InterfaceMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAliasDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub type_parameters: Vec<TypeParameter>,
    pub return_type: Option<TypeNode>,
    pub body: TypeAliasBody,
}

impl TypeAliasDeclaration {
    pub fn alias_type(&self) -> Option<&TypeNode> {
        match &self.body {
            TypeAliasBody::Alias(type_node) => Some(type_node),
            TypeAliasBody::Computation(_) => None,
        }
    }

    pub fn computation(&self) -> Option<&TypeComputationBlock> {
        match &self.body {
            TypeAliasBody::Alias(_) => None,
            TypeAliasBody::Computation(block) => Some(block),
        }
    }

    pub fn is_computation(&self) -> bool {
        matches!(self.body, TypeAliasBody::Computation(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeAliasBody {
    Alias(TypeNode),
    Computation(TypeComputationBlock),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceMember {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub kind: InterfaceMemberKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterfaceMemberKind {
    Field(InterfaceFieldDeclaration),
    Method(InterfaceMethodDeclaration),
    Getter(InterfaceMethodDeclaration),
    Setter(InterfaceMethodDeclaration),
    IndexSignature(IndexSignatureDeclaration),
    CallSignature(InterfaceCallSignature),
    ConstructSignature(InterfaceCallSignature),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceFieldDeclaration {
    pub span: Span,
    pub modifiers: MemberModifiers,
    pub name: MemberName,
    pub optional: bool,
    pub type_node: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceMethodDeclaration {
    pub span: Span,
    pub name: MemberName,
    pub optional: bool,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: Option<BlockStatement>,
    /// Whether a `.d.tsp` interface member was marked with the `default`
    /// modifier. Declaration files have no method bodies, so this records
    /// that the member already has a default implementation.
    pub is_default: bool,
    pub is_async: bool,
    pub is_generator: bool,
}

impl InterfaceMethodDeclaration {
    /// Whether this interface member provides a default implementation.
    ///
    /// Regular `.tsp` interfaces express defaults through a `{ ... }` body;
    /// declaration-file interfaces express them through the `default` modifier.
    pub fn has_default_implementation(&self) -> bool {
        self.is_default || self.body.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceCallSignature {
    pub span: Span,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeReturnDeclaration {
    pub span: Span,
    pub type_node: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeComputationBlock {
    pub span: Span,
    pub statements: Vec<TypeComputationStatement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeComputationStatement {
    TypeAlias(TypeAliasDeclaration),
    Return(TypeReturnDeclaration),
    If(TypeComputationIfStatement),
    Block(TypeComputationBlock),
}

impl TypeComputationStatement {
    pub fn span(&self) -> Span {
        match self {
            Self::TypeAlias(type_alias) => type_alias.span,
            Self::Return(return_type) => return_type.span,
            Self::If(if_statement) => if_statement.span,
            Self::Block(block) => block.span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeComputationIfStatement {
    pub span: Span,
    pub condition: TypeNode,
    pub then_branch: TypeComputationBlock,
    pub else_branch: Option<Box<TypeComputationStatement>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: EntityName,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclareGlobalDeclaration {
    pub span: Span,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub constructor: Option<AnnotationConstructorDeclaration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationConstructorDeclaration {
    pub span: Span,
    pub parameters: Vec<Parameter>,
    pub body: BlockStatement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroDeclaration {
    pub span: Span,
    pub annotations: Vec<Annotation>,
    pub name: Identifier,
    pub is_async: bool,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub parameter_list_end: usize,
    pub return_type: Option<TypeNode>,
    pub body: BlockStatement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableKind {
    Let,
    Const,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableStatement {
    pub span: Span,
    pub kind: VariableKind,
    pub declarations: Vec<VariableDeclarator>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableDeclarator {
    pub span: Span,
    pub pattern: BindingPattern,
    pub type_node: Option<TypeNode>,
    pub initializer: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnStatement {
    pub span: Span,
    pub argument: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfStatement {
    pub span: Span,
    pub condition: Expression,
    pub then_branch: Box<Statement>,
    pub else_branch: Option<Box<Statement>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhileStatement {
    pub span: Span,
    pub condition: Expression,
    pub body: Box<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoWhileStatement {
    pub span: Span,
    pub body: Box<Statement>,
    pub condition: Expression,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForInitializer {
    Variable(VariableStatement),
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForStatement {
    pub span: Span,
    pub initializer: Option<ForInitializer>,
    pub condition: Option<Expression>,
    pub update: Option<Expression>,
    pub body: Box<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForEachBinding {
    Variable(VariableStatement),
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForInStatement {
    pub span: Span,
    pub binding: ForEachBinding,
    pub expression: Expression,
    pub body: Box<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForOfStatement {
    pub span: Span,
    pub is_await: bool,
    pub binding: ForEachBinding,
    pub expression: Expression,
    pub body: Box<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakStatement {
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueStatement {
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TryStatement {
    pub span: Span,
    pub body: BlockStatement,
    pub catch_clauses: Vec<CatchClause>,
    pub finally_body: Option<BlockStatement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchClause {
    pub span: Span,
    pub parameter: Option<CatchParameter>,
    pub body: BlockStatement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchParameter {
    pub span: Span,
    pub name: Identifier,
    pub type_node: Option<TypeNode>,
    pub pattern: Option<Pattern>,
    pub guard: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsingStatement {
    pub span: Span,
    pub is_await: bool,
    pub declarations: Vec<UsingDeclarator>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsingDeclarator {
    pub span: Span,
    pub name: Identifier,
    pub type_node: Option<TypeNode>,
    pub initializer: Expression,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockStatement {
    pub span: Span,
    pub statements: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpressionStatement {
    pub span: Span,
    pub has_semicolon: bool,
    pub expression: Expression,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub span: Span,
    pub kind: ExpressionKind,
}

impl Expression {
    pub(crate) fn literal_iteration_nonempty(&self, keys: bool) -> Option<bool> {
        match &self.kind {
            ExpressionKind::Parenthesized(inner) => inner.literal_iteration_nonempty(keys),
            ExpressionKind::StringLiteral(literal) => Some(!literal.value.is_empty()),
            ExpressionKind::ArrayLiteral(elements) => {
                let mut nonempty = Some(false);
                for element in elements {
                    let contributes = match element {
                        ArrayElement::Expression(_) => Some(true),
                        ArrayElement::Hole => (!keys).then_some(true),
                        ArrayElement::Spread(spread) => {
                            spread.argument.literal_iteration_nonempty(false)
                        }
                    };
                    match contributes {
                        Some(true) => return Some(true),
                        None => nonempty = None,
                        Some(false) => {}
                    }
                }
                nonempty
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpressionKind {
    Identifier(Identifier),
    IntLiteral(String),
    FloatLiteral(String),
    StringLiteral(StringLiteral),
    BooleanLiteral(bool),
    NullLiteral,
    UndefinedLiteral,
    This,
    Super,
    ArrayLiteral(Vec<ArrayElement>),
    Parenthesized(Box<Expression>),
    Unary {
        operator: UnaryOperator,
        operand: Box<Expression>,
    },
    Update {
        operator: UpdateOperator,
        prefix: bool,
        operand: Box<Expression>,
    },
    Binary {
        left: Box<Expression>,
        operator: BinaryOperator,
        right: Box<Expression>,
    },
    InstanceOf {
        value: Box<Expression>,
        type_node: TypeNode,
    },
    Conditional {
        condition: Box<Expression>,
        when_true: Box<Expression>,
        when_false: Box<Expression>,
    },
    Assignment {
        target: Box<Expression>,
        operator: AssignmentOperator,
        value: Box<Expression>,
    },
    Call {
        callee: Box<Expression>,
        type_arguments: Vec<TypeNode>,
        arguments: Vec<CallArgument>,
        trailing_closure: Option<Box<ArrowFunctionExpression>>,
        optional: bool,
    },
    Member {
        object: Box<Expression>,
        property: Identifier,
        optional: bool,
    },
    Index {
        object: Box<Expression>,
        index: Box<Expression>,
        optional: bool,
    },
    New {
        callee: Box<Expression>,
        type_arguments: Vec<TypeNode>,
        arguments: Vec<CallArgument>,
        trailing_closure: Option<Box<ArrowFunctionExpression>>,
    },
    Await(Box<Expression>),
    Yield(YieldExpression),
    Arrow(Box<ArrowFunctionExpression>),
    Function(Box<FunctionExpression>),
    Class(Box<ClassExpression>),
    Import(Box<ImportExpression>),
    As {
        expression: Box<Expression>,
        type_node: TypeNode,
    },
    Match(Box<MatchExpression>),
    Template(TemplateLiteral),
    Quote(QuoteExpression),
    Annotation(Box<Annotation>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YieldExpression {
    pub span: Span,
    pub delegate: bool,
    pub argument: Option<Box<Expression>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionExpression {
    pub span: Span,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: BlockStatement,
    pub is_async: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassExpression {
    pub span: Span,
    pub name: Option<Identifier>,
    pub is_abstract: bool,
    pub type_parameters: Vec<TypeParameter>,
    pub extends: Option<ClassHeritage>,
    pub implements: Vec<TypeNode>,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportExpression {
    pub span: Span,
    pub argument: Box<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchExpression {
    pub span: Span,
    pub subject: Box<Expression>,
    pub arms: Vec<MatchArm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub span: Span,
    pub pattern: Pattern,
    pub guard: Option<Expression>,
    pub body: MatchArmBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchArmBody {
    Expression(Box<Expression>),
    Block(BlockStatement),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub span: Span,
    pub kind: PatternKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternKind {
    Wildcard,
    Hole,
    Binding(Identifier),
    Literal(PatternLiteral),
    FloatConstant(Identifier),
    Type {
        binding: Option<Identifier>,
        type_node: TypeNode,
    },
    Or(Vec<Pattern>),
    Array(ArrayPattern),
    Enum {
        name: EntityName,
        member: Identifier,
        payload: Option<Vec<Pattern>>,
    },
    Rest(Box<Pattern>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternLiteral {
    Int(String),
    Float(String),
    String(StringLiteral),
    Boolean(bool),
    Null,
    Undefined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayPattern {
    pub span: Span,
    pub elements: Vec<Pattern>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateLiteral {
    pub span: Span,
    pub quasis: Vec<TemplateQuasi>,
    pub expressions: Vec<Expression>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateQuasi {
    pub span: Span,
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteExpression {
    pub span: Span,
    pub category: QuoteCategory,
    pub body: QuoteBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteCategory {
    SourceFile,
    SourceFileNode,
    TypeNode,
    ClassDeclaration,
    FunctionDeclaration,
    InterfaceDeclaration,
    EnumDeclaration,
    TypeAliasDeclaration,
    NamespaceDeclaration,
    AnnotationDeclaration,
    MacroDeclaration,
    ImportDeclaration,
    ExportDeclaration,
    Expression,
    Statement,
    Declaration,
    ClassMember,
    InterfaceMember,
    Parameter,
    Pattern,
    Identifier,
    Annotation,
    Generic,
}

impl QuoteCategory {
    /// Whether a quote at this category yields statement nodes (a statement or
    /// declaration target position).
    pub(crate) fn is_statement_position(self) -> bool {
        matches!(
            self,
            Self::Statement
                | Self::Declaration
                | Self::ClassDeclaration
                | Self::FunctionDeclaration
                | Self::InterfaceDeclaration
                | Self::EnumDeclaration
                | Self::TypeAliasDeclaration
                | Self::NamespaceDeclaration
                | Self::AnnotationDeclaration
                | Self::MacroDeclaration
                | Self::ImportDeclaration
                | Self::ExportDeclaration
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteBody {
    pub span: Span,
    pub items: Vec<QuoteItem>,
    pub node: Option<Box<QuoteNode>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteItem {
    Syntax(QuoteSyntax),
    Interpolation(QuoteInterpolation),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteSyntax {
    pub span: Span,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteInterpolation {
    pub span: Span,
    pub is_spread: bool,
    pub expression: Expression,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteNode {
    SourceFile(Box<SourceFile>),
    Type(TypeNode),
    Statement(Box<Statement>),
    Expression(Box<Expression>),
    Pattern(Pattern),
    Identifier(Identifier),
    Annotation(Annotation),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayElement {
    Expression(Expression),
    Spread(SpreadElement),
    Hole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallArgument {
    Expression(Expression),
    Spread(SpreadElement),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadElement {
    pub span: Span,
    pub argument: Box<Expression>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Negate,
    Positive,
    Not,
    BitwiseNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOperator {
    Increment,
    Decrement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Exponent,
    Equal,
    StrictEqual,
    NotEqual,
    StrictNotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    LogicalAnd,
    LogicalOr,
    NullishCoalescing,
    ShiftLeft,
    ShiftRight,
    UnsignedShiftRight,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentOperator {
    Assign,
    AddAssign,
    SubtractAssign,
    MultiplyAssign,
    DivideAssign,
    RemainderAssign,
    ExponentAssign,
    LogicalAndAssign,
    LogicalOrAssign,
    NullishAssign,
    BitwiseAndAssign,
    BitwiseOrAssign,
    BitwiseXorAssign,
    ShiftLeftAssign,
    ShiftRightAssign,
    UnsignedShiftRightAssign,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrowFunctionExpression {
    pub span: Span,
    pub parameter_list_end: Option<usize>,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Option<TypeNode>,
    pub body: ArrowFunctionBody,
    pub is_async: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowFunctionBody {
    Block(BlockStatement),
    Expression(Box<Expression>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNode {
    pub span: Span,
    pub kind: TypeNodeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeNodeKind {
    Named {
        name: Identifier,
        arguments: Vec<TypeNode>,
    },
    Qualified {
        name: EntityName,
        arguments: Vec<TypeNode>,
    },
    Infer {
        name: Identifier,
        constraint: Option<Box<TypeNode>>,
    },
    Wildcard,
    Literal(TypeLiteral),
    TypeQuery(TypeQuery),
    Array(Box<TypeNode>),
    IndexedAccess {
        object_type: Box<TypeNode>,
        index_type: Box<TypeNode>,
    },
    Readonly(Box<TypeNode>),
    Tuple(Vec<TypeNode>),
    Union(Vec<TypeNode>),
    Intersection(Vec<TypeNode>),
    Optional(Box<TypeNode>),
    Rest(Box<TypeNode>),
    NamedTupleElement {
        name: Identifier,
        optional: bool,
        type_node: Box<TypeNode>,
    },
    Parenthesized(Box<TypeNode>),
    Function(TypeFunction),
    Conditional {
        check_type: Box<TypeNode>,
        extends_type: Box<TypeNode>,
        true_type: Box<TypeNode>,
        false_type: Box<TypeNode>,
    },
    Comparison {
        left: Box<TypeNode>,
        operator: TypeComparisonOperator,
        right: Box<TypeNode>,
    },
    Object(TypeObject),
    Mapped(TypeMapped),
    TemplateLiteral(TemplateLiteralType),
    Match(TypeMatchExpression),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeComparisonOperator {
    InstanceOf,
    Equal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeFunction {
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<TypeFunctionParameter>,
    pub type_node: Box<TypeNode>,
    pub is_construct: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeFunctionParameter {
    pub span: Span,
    pub name: Option<Identifier>,
    pub type_node: TypeNode,
    pub optional: bool,
    pub is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMapped {
    pub type_parameter: Identifier,
    pub constraint: Box<TypeNode>,
    pub name_type: Option<Box<TypeNode>>,
    pub value_type: Box<TypeNode>,
    pub optional: TypeMappedModifier,
    pub readonly: TypeMappedModifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeMappedModifier {
    Preserve,
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeObject {
    pub members: Vec<TypeMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMember {
    pub span: Span,
    pub kind: TypeMemberKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMemberKind {
    Property(TypePropertySignature),
    Method(TypeMethodSignature),
    Getter(TypeMethodSignature),
    Setter(TypeMethodSignature),
    IndexSignature(IndexSignatureDeclaration),
    CallSignature(TypeFunction),
    ConstructSignature(TypeFunction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypePropertySignature {
    pub span: Span,
    pub readonly: bool,
    pub name: TypeMemberName,
    pub optional: bool,
    pub type_node: TypeNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMethodSignature {
    pub span: Span,
    pub name: TypeMemberName,
    pub optional: bool,
    pub type_parameters: Vec<TypeParameter>,
    pub parameters: Vec<TypeFunctionParameter>,
    pub return_type: Option<TypeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMemberName {
    Identifier(Identifier),
    String(StringLiteral),
    Number { span: Span, text: String },
}

impl TypeMemberName {
    pub fn span(&self) -> Span {
        match self {
            Self::Identifier(identifier) => identifier.span,
            Self::String(string) => string.span,
            Self::Number { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateLiteralType {
    pub quasis: Vec<TemplateQuasi>,
    pub types: Vec<TypeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatchExpression {
    pub span: Span,
    pub subject: Box<TypeNode>,
    pub arms: Vec<TypeMatchArm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatchArm {
    pub span: Span,
    pub pattern: TypeNode,
    pub guard: Option<TypeNode>,
    pub body: TypeMatchArmBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMatchArmBody {
    Type(TypeNode),
    Block(TypeMatchBlock),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeMatchBlock {
    pub span: Span,
    pub statements: Vec<TypeMatchBlockStatement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMatchBlockStatement {
    Yield {
        span: Span,
        type_node: TypeNode,
    },
    Return {
        span: Span,
        type_node: TypeNode,
    },
    Expression {
        span: Span,
        type_node: TypeNode,
        has_semicolon: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeLiteral {
    String(StringLiteral),
    Int(String),
    Float(String),
    Boolean(bool),
    Null,
    Undefined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeQuery {
    pub span: Span,
    pub operand: TypeQueryOperand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeQueryOperand {
    EntityName(EntityName),
    Import(StringLiteral),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityName {
    pub span: Span,
    pub segments: Vec<Identifier>,
}

#[cfg(test)]
mod syntax_kind_tests {
    use super::{SyntaxKind, AST_NODE_TYPE_NAMES};

    #[test]
    fn syntax_kind_reuses_only_canonical_node_categories() {
        for name in AST_NODE_TYPE_NAMES {
            assert_eq!(
                SyntaxKind::from_name(name).map(SyntaxKind::as_str),
                Some(*name)
            );
        }

        assert_eq!(SyntaxKind::from_name("Type"), None);
        assert_eq!(SyntaxKind::from_name("SyntaxKind"), None);
        assert_eq!(SyntaxKind::from_name("NumericLiteral"), None);
    }
}
