//! Lightweight syntax index over one parsed module.
//!
//! Hover and go-to-definition need AST context that the semantic model does
//! not retain: parameter names, generic bounds, declaration spans for JSDoc
//! extraction, module specifier strings, and the enclosing call/member site
//! of a cursor. [`ModuleIndex`] walks a parsed `SourceFile` once and records those
//! facts as borrowed references, avoiding any duplicate parsing.
//!
//! The module is split by concern: [`cache`] owns the AST-lifetime wrapper
//! and per-document cache, [`queries`] answers cursor-oriented lookups, and
//! [`spans`] holds the shared span/display helpers. The compact submodules
//! `decl`, `items`, `walker`, `types`, and `ref_sites` fill the index.

mod cache;
mod decl;
mod items;
mod queries;
mod ref_sites;
mod spans;
mod types;
mod walker;

pub use cache::{ModuleIndexCache, OwnedModuleIndex};
pub use spans::span_contains;

pub(super) use spans::{binding_idents, type_parameter_display};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BindingPattern, ClassDeclaration, ClassMember, EffectDeclaration, EffectOperation,
    EnumDeclaration, Expr, FunctionDeclaration, Ident, ImportSpecifier, InterfaceDeclaration,
    InterfaceMember, MacroDeclaration, NamespaceDeclaration, NodeId, Parameter, QualifiedName,
    QuoteExpr, QuotePart, TypeDeclaration, TypeNode, TypeParameter, VariableKind,
};

/// Which kind of declaration owns a syntax entry.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum OwnerKind {
    #[default]
    None,
    Namespace,
    Class,
    Interface,
    Enum,
}

/// Enclosing declaration context for a syntax entry.
#[derive(Clone, Debug, Default)]
pub struct OwnerInfo {
    pub kind: OwnerKind,
    pub name: String,
}

impl OwnerInfo {
    /// No enclosing nominal or namespace context.
    pub fn none() -> Self {
        Self::default()
    }

    /// A namespace context with the dotted namespace path as `name`.
    pub fn namespace(name: String) -> Self {
        Self {
            kind: OwnerKind::Namespace,
            name,
        }
    }

    /// A class context.
    pub fn class(name: String) -> Self {
        Self {
            kind: OwnerKind::Class,
            name,
        }
    }

    /// An interface context.
    pub fn interface(name: String) -> Self {
        Self {
            kind: OwnerKind::Interface,
            name,
        }
    }

    /// An enum context.
    pub fn enumeration(name: String) -> Self {
        Self {
            kind: OwnerKind::Enum,
            name,
        }
    }

    /// Whether no owner context is present.
    pub fn is_none(&self) -> bool {
        self.kind == OwnerKind::None
    }
}

/// The class or interface declaration enclosing a byte offset.
#[derive(Clone, Copy, Debug)]
pub struct EnclosingOwner<'a> {
    /// Span of the class or interface name.
    pub name_span: Span,
    /// Span of the whole class or interface declaration.
    pub full_span: Span,
    /// The enclosing declaration node.
    pub declaration: EnclosingDeclaration<'a>,
}

/// The declaration kind behind an [`EnclosingOwner`].
#[derive(Clone, Copy, Debug)]
pub enum EnclosingDeclaration<'a> {
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
}

impl<'a> EnclosingOwner<'a> {
    /// Returns the declared class or interface name.
    pub fn name(&self) -> &'a str {
        match self.declaration {
            EnclosingDeclaration::Class(class) => class
                .name
                .as_ref()
                .map(|name| name.name.as_str())
                .unwrap_or("default"),
            EnclosingDeclaration::Interface(interface) => interface.name.name.as_str(),
        }
    }

    /// Returns the parent class reference span in a class `extends` clause.
    ///
    /// The span covers the parent type name without type arguments, so its
    /// start offset can be passed to `SemanticModel::symbol_at`.
    pub fn extends_span(&self) -> Option<Span> {
        match self.declaration {
            EnclosingDeclaration::Class(class) => {
                class.extends.as_ref().map(|extends| extends.name.span)
            }
            EnclosingDeclaration::Interface(_) => None,
        }
    }
}

/// A constant or tagged enum member.
#[derive(Clone, Copy)]
pub enum EnumMemberRef<'a> {
    Constant(&'a tsp_syntax::ast::ConstantEnumMember),
    Tagged(&'a tsp_syntax::ast::TaggedEnumMember),
}

impl<'a> EnumMemberRef<'a> {
    pub fn name(&self) -> &'a Ident {
        match self {
            Self::Constant(member) => &member.name,
            Self::Tagged(member) => &member.name,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Self::Constant(member) => member.span,
            Self::Tagged(member) => member.span,
        }
    }
}

/// The declaration form recorded at a name span.
pub enum DeclKind<'a> {
    Function(&'a FunctionDeclaration),
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
    Enum(&'a EnumDeclaration),
    EnumMember {
        owner: &'a EnumDeclaration,
        member: EnumMemberRef<'a>,
    },
    TypeAlias(&'a tsp_syntax::ast::TypeAliasStmt),
    TypeBlock(&'a TypeDeclaration),
    Variable {
        kind: VariableKind,
        is_top_level: bool,
        pattern: &'a BindingPattern,
        ty: Option<&'a TypeNode>,
    },
    Parameter {
        param: &'a Parameter,
    },
    /// A binding introduced by a match or catch pattern.
    PatternBinding {
        is_mutable: bool,
        is_catch_param: bool,
        is_match_param: bool,
        ty: Option<&'a TypeNode>,
    },
    TypeParameter {
        param: &'a TypeParameter,
        owner_display: String,
    },
    Namespace(&'a NamespaceDeclaration),
    Annotation(&'a tsp_syntax::ast::AnnotationDeclaration),
    Macro(&'a MacroDeclaration),
    ClassMember {
        owner: &'a ClassDeclaration,
        member: &'a ClassMember,
    },
    InterfaceMember {
        owner: &'a InterfaceDeclaration,
        member: &'a InterfaceMember,
    },
    Effect(&'a EffectDeclaration),
    EffectOperation {
        owner: &'a EffectDeclaration,
        operation: &'a EffectOperation,
    },
    /// The `resume` parameter bound by an effect `catch` handler.
    ResumeBinding,
}

/// One named declaration site in a module.
pub struct DeclEntry<'a> {
    pub name: String,
    pub name_span: Span,
    pub full_span: Span,
    pub node: Option<NodeId>,
    pub owner: OwnerInfo,
    pub kind: DeclKind<'a>,
}

/// The lexical extent in which one generic declaration's type parameters are
/// visible. `span` covers the owning declaration and `params` are the names
/// introduced by its type-parameter list.
pub struct TypeParameterScope<'a> {
    pub span: Span,
    pub params: &'a [TypeParameter],
}

/// A member access expression such as `receiver.property`.
pub struct MemberSite<'a> {
    pub object: &'a Expr,
    pub property: &'a Ident,
}

/// A qualified enum pattern member site such as `EnumName.Variant` in a
/// match arm. `receiver` retains the complete qualified path before the final
/// member, so semantic resolution can follow imported/nested namespace owners
/// instead of reducing the site to only its penultimate identifier.
pub struct PatternMemberSite<'a> {
    pub receiver: &'a QualifiedName,
    pub dot_span: Span,
    pub member: &'a Ident,
}

/// A call expression and its callee.
pub struct CallSite<'a> {
    pub call: &'a Expr,
    pub callee: &'a Expr,
}

/// A named import or re-export binding (`import { Name as Alias } from "..."`).
pub struct ImportSite<'a> {
    pub source: &'a str,
    pub decl_span: Span,
    pub specifier: &'a ImportSpecifier,
}

/// One identifier-like reference site in a module.
///
/// `node` is the syntax node whose entry appears in the semantic model's
/// `value_refs` or `type_refs` maps, and `span` is the identifier span that a
/// rename or reference search should report.
pub struct RefSite {
    pub node: NodeId,
    pub span: Span,
}

/// Indexed syntax facts for one module.
pub struct ModuleIndex<'a> {
    pub decls: Vec<DeclEntry<'a>>,
    pub type_parameter_scopes: Vec<TypeParameterScope<'a>>,
    pub members: Vec<MemberSite<'a>>,
    pub pattern_members: Vec<PatternMemberSite<'a>>,
    pub calls: Vec<CallSite<'a>>,
    pub imports: Vec<ImportSite<'a>>,
    pub module_specifiers: Vec<(&'a str, Span)>,
    pub ref_sites: Vec<RefSite>,
    pub this_spans: Vec<Span>,
    pub super_spans: Vec<Span>,
    /// Identifier spans written by assignments or update expressions.
    pub write_spans: Vec<Span>,
    macro_bodies: Vec<Span>,
    pub(crate) quotes: Vec<&'a QuoteExpr>,
    quote_parts: Vec<&'a QuotePart>,
    member_receivers: Vec<&'a Expr>,
    pattern_member_ends: Vec<u32>,
    decl_ends: Vec<u32>,
    member_ends: Vec<u32>,
    call_ends: Vec<u32>,
    macro_body_ends: Vec<u32>,
    quote_part_ends: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use tsp_diagnostics::SourceId;
    use tsp_syntax::ast::{ExportKind, ModuleItem};

    #[test]
    fn module_specifier_source_span_covers_exact_literal_with_and_without_semicolon() {
        for source in [
            "import { X } from \"std/types\";",
            "import { X } from \"std/types\";   \n",
            "import { X } from \"std/types\"",
            "import type { X } from 'std/types';\n",
            "export { X } from \"./models\";",
            "export type * as Ns from \"std/types\";",
            "export * from \"./models\"",
            "import \"side-effect\";",
        ] {
            let parsed = tsp_syntax::parse(SourceId(0), source);
            assert!(
                !parsed.diagnostics.has_errors(),
                "unexpected diagnostics for {source:?}: {:?}",
                parsed.diagnostics
            );
            let (span, literal) = match &parsed.file.items[0] {
                ModuleItem::Import(declaration) => {
                    (declaration.source_span, declaration.source.as_str())
                }
                ModuleItem::Export(declaration) => {
                    let literal = match &declaration.kind {
                        ExportKind::Named(_, Some(literal)) | ExportKind::All(_, literal) => {
                            literal.as_str()
                        }
                        other => panic!("unexpected export kind for {source:?}: {other:?}"),
                    };
                    (declaration.source_span, literal)
                }
                other => panic!("unexpected module item for {source:?}: {other:?}"),
            };
            let span =
                span.unwrap_or_else(|| panic!("missing module specifier span for {source:?}"));
            assert_eq!(
                &source[span.start as usize..span.end as usize],
                literal,
                "module specifier span must cover only the exact string literal for {source:?}"
            );
            assert!(
                !source[span.start as usize..span.end as usize].contains(';'),
                "module specifier span must exclude a trailing semicolon for {source:?}"
            );
        }
    }

    #[test]
    fn export_without_from_has_no_source_span() {
        let parsed = tsp_syntax::parse(SourceId(0), "export { X };");
        assert!(!parsed.diagnostics.has_errors());
        let ModuleItem::Export(declaration) = &parsed.file.items[0] else {
            panic!("expected export declaration");
        };
        assert!(declaration.source_span.is_none());
    }
}
