//! Lightweight syntax index over one parsed module.
//!
//! Hover and go-to-definition need AST context that the semantic model does
//! not retain: parameter names, generic bounds, declaration spans for JSDoc
//! extraction, module specifier strings, and the enclosing call/member site
//! of a cursor. [`ModuleIndex`] walks a [`SourceFile`] once and records those
//! facts as borrowed references, avoiding any duplicate parsing.

mod decl;
mod items;
mod ref_sites;
mod types;
mod walker;

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{
    BindingPattern, ClassDeclaration, ClassMember, EnumDeclaration, Expr, FunctionDeclaration,
    Ident, ImportSpecifier, InterfaceDeclaration, InterfaceMember, MacroDeclaration,
    NamespaceDeclaration, NodeId, Parameter, SourceFile, TypeDeclaration, TypeNode, TypeParameter,
    VariableKind,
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

/// A member access expression such as `receiver.property`.
pub struct MemberSite<'a> {
    pub object: &'a Expr,
    pub property: &'a Ident,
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
    pub members: Vec<MemberSite<'a>>,
    pub calls: Vec<CallSite<'a>>,
    pub imports: Vec<ImportSite<'a>>,
    pub module_specifiers: Vec<(&'a str, Span)>,
    pub ref_sites: Vec<RefSite>,
    pub this_spans: Vec<Span>,
    pub super_spans: Vec<Span>,
    /// Identifier spans written by assignments or update expressions.
    pub write_spans: Vec<Span>,
}

/// Owned wrapper around a [`ModuleIndex`] that keeps the parsed
/// [`SourceFile`] it borrows from alive for as long as the index exists.
pub struct OwnedModuleIndex {
    // Drop order matters: `index` borrows from `_ast` and drops first.
    index: ModuleIndex<'static>,
    _ast: Arc<SourceFile>,
}

impl OwnedModuleIndex {
    fn build(ast: Arc<SourceFile>) -> Self {
        // SAFETY: `_ast` owns the `Arc<SourceFile>` allocation for the whole
        // lifetime of the returned value. The allocation is immutable and
        // address-stable, and the `index` field is dropped before `_ast`, so
        // every reference stored in `index` stays valid while it is alive.
        let source: &'static SourceFile = unsafe { &*Arc::as_ptr(&ast) };
        Self {
            index: ModuleIndex::build(source),
            _ast: ast,
        }
    }
}

impl Deref for OwnedModuleIndex {
    type Target = ModuleIndex<'static>;

    fn deref(&self) -> &Self::Target {
        &self.index
    }
}

/// Cache of syntax indexes keyed by the identity of the parsed AST.
///
/// A cache can be shared across requests (the workspace keeps one per open
/// document) because entries are keyed by the `Arc<SourceFile>` allocation
/// pointer and own a cloned `Arc` keep-alive. Rebuilding a semantic model
/// produces fresh allocations, so stale entries are never reused by mistake.
pub struct ModuleIndexCache {
    entries: Mutex<HashMap<usize, Arc<OwnedModuleIndex>>>,
}

impl Default for ModuleIndexCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleIndexCache {
    /// Creates an empty index cache.
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Returns the cached index for `ast`, building it once per AST.
    pub fn get(&self, _source_id: SourceId, ast: &Arc<SourceFile>) -> Arc<OwnedModuleIndex> {
        let key = Arc::as_ptr(ast) as usize;
        {
            let entries = self
                .entries
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(index) = entries.get(&key) {
                return Arc::clone(index);
            }
        }
        let index = Arc::new(OwnedModuleIndex::build(Arc::clone(ast)));
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(key, Arc::clone(&index));
        index
    }

    /// Returns the number of cached indexes.
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    /// Returns whether the cache contains no indexes.
    pub fn is_empty(&self) -> bool {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }
}

impl<'a> ModuleIndex<'a> {
    /// Builds an index for `ast`.
    pub fn build(ast: &'a SourceFile) -> Self {
        walker::walk_module(ast)
    }

    /// Returns the innermost declaration whose name span contains `offset`.
    pub fn decl_at(&self, offset: u32) -> Option<&DeclEntry<'a>> {
        let mut best: Option<&DeclEntry<'a>> = None;
        for entry in &self.decls {
            if !span_contains(entry.name_span, offset) {
                continue;
            }
            if best.is_none_or(|current| entry.name_span.len() < current.name_span.len()) {
                best = Some(entry);
            }
        }
        best
    }

    /// Finds the declaration entry matching a symbol's declaration span.
    pub fn decl_by_span(&self, span: Span) -> Option<&DeclEntry<'a>> {
        if let Some(entry) = self
            .decls
            .iter()
            .find(|entry| entry.name_span.source == span.source && entry.name_span == span)
        {
            return Some(entry);
        }
        self.decls.iter().find(|entry| {
            entry.full_span.source == span.source
                && span_contains(entry.full_span, span.start)
                && matches!(
                    entry.kind,
                    DeclKind::Variable { .. }
                        | DeclKind::Parameter { .. }
                        | DeclKind::PatternBinding { .. }
                )
        })
    }

    /// Returns the innermost member access whose property name contains `offset`.
    pub fn member_at(&self, offset: u32) -> Option<&MemberSite<'a>> {
        let mut best: Option<&MemberSite<'a>> = None;
        for site in &self.members {
            if !span_contains(site.property.span, offset) {
                continue;
            }
            if best.is_none_or(|current| site.property.span.len() < current.property.span.len()) {
                best = Some(site);
            }
        }
        best
    }

    /// Returns the precise `this` keyword span containing `offset`, if any.
    ///
    /// Only AST keyword nodes (type and expression positions) are recorded, so
    /// comments and string literals containing the word `this` never match.
    pub fn this_span_at(&self, offset: u32) -> Option<Span> {
        self.this_spans
            .iter()
            .copied()
            .find(|span| span_contains(*span, offset))
    }

    /// Returns the precise `super` keyword span containing `offset`, if any.
    ///
    /// Only AST expression nodes are recorded, so comments and string
    /// literals containing the word `super` never match.
    pub fn super_span_at(&self, offset: u32) -> Option<Span> {
        self.super_spans
            .iter()
            .copied()
            .find(|span| span_contains(*span, offset))
    }

    /// Returns the innermost class or interface declaration containing `offset`.
    pub fn enclosing_owner_at(&self, offset: u32) -> Option<EnclosingOwner<'a>> {
        let mut best: Option<&DeclEntry<'a>> = None;
        for entry in &self.decls {
            if !matches!(entry.kind, DeclKind::Class(_) | DeclKind::Interface(_)) {
                continue;
            }
            if !span_contains(entry.full_span, offset) {
                continue;
            }
            if best.is_none_or(|current| entry.full_span.len() < current.full_span.len()) {
                best = Some(entry);
            }
        }
        let entry = best?;
        let declaration = match &entry.kind {
            DeclKind::Class(class) => EnclosingDeclaration::Class(class),
            DeclKind::Interface(interface) => EnclosingDeclaration::Interface(interface),
            _ => return None,
        };
        Some(EnclosingOwner {
            name_span: entry.name_span,
            full_span: entry.full_span,
            declaration,
        })
    }

    /// Returns the innermost call whose callee name contains `offset`.
    pub fn call_at(&self, offset: u32) -> Option<&CallSite<'a>> {
        let mut best: Option<(&CallSite<'a>, u32)> = None;
        for site in &self.calls {
            let target = callee_target_span(site.callee);
            if !span_contains(target, offset) {
                continue;
            }
            if best.is_none_or(|(_, len)| target.len() < len) {
                best = Some((site, target.len()));
            }
        }
        best.map(|(site, _)| site)
    }

    /// Returns the import specifier binding whose name or alias contains `offset`.
    pub fn import_specifier_at(&self, offset: u32) -> Option<&ImportSite<'a>> {
        for site in &self.imports {
            if span_contains(site.specifier.name.span, offset) {
                return Some(site);
            }
            if let Some(alias) = &site.specifier.alias {
                if span_contains(alias.span, offset) {
                    return Some(site);
                }
            }
        }
        None
    }

    /// Returns the module specifier string literal containing `offset`.
    pub fn module_specifier_at(&self, offset: u32) -> Option<(&'a str, Span)> {
        self.module_specifiers
            .iter()
            .copied()
            .find(|(_, span)| span_contains(*span, offset))
    }

    /// Counts function overload declarations sharing `entry`'s name and owner.
    pub fn function_overload_count(&self, entry: &DeclEntry<'a>) -> usize {
        let count = self
            .decls
            .iter()
            .filter(|other| {
                matches!(other.kind, DeclKind::Function(_))
                    && other.name == entry.name
                    && other.owner.kind == entry.owner.kind
                    && other.owner.name == entry.owner.name
            })
            .count();
        count.max(1)
    }
}

fn callee_target_span(callee: &Expr) -> Span {
    match &callee.kind {
        tsp_syntax::ast::ExprKind::Member { property, .. } => property.span,
        tsp_syntax::ast::ExprKind::Ident(ident) => ident.span,
        _ => callee.span,
    }
}

/// Returns whether `offset` lies inside `span` (inclusive for empty spans).
pub fn span_contains(span: Span, offset: u32) -> bool {
    if span.is_empty() {
        return offset == span.start;
    }
    span.start <= offset && offset < span.end
}

pub(super) fn module_specifier_span(decl_span: Span, source: &str) -> Option<Span> {
    let len = source.len() as u32;
    if len < 2 || decl_span.len() < len {
        return None;
    }
    Some(Span::new(
        decl_span.source,
        decl_span.end - len,
        decl_span.end,
    ))
}

pub(super) fn type_parameter_display(name: &str, params: &[TypeParameter]) -> String {
    if params.is_empty() {
        return name.to_string();
    }
    let names: Vec<&str> = params
        .iter()
        .map(|param| param.name.name.as_str())
        .collect();
    format!("{name}<{}>", names.join(", "))
}

/// Collects every identifier bound by a binding pattern in source order.
pub(super) fn binding_idents(pattern: &BindingPattern) -> Vec<&Ident> {
    fn collect<'a>(pattern: &'a BindingPattern, out: &mut Vec<&'a Ident>) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                if !name.name.is_empty() {
                    out.push(name);
                }
            }
            BindingPattern::Array { elements, rest, .. } => {
                for element in elements.iter().flatten() {
                    collect(element, out);
                }
                if let Some(rest) = rest {
                    collect(rest, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    collect(pattern, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsp_syntax::ast::{ExportKind, ModuleItem};

    #[test]
    fn module_specifier_span_covers_exact_literal_with_and_without_semicolon() {
        for source in [
            "import { X } from \"std/types\";",
            "import { X } from \"std/types\";   \n",
            "import { X } from \"std/types\"",
            "import type { X } from 'std/types';\n",
            "export { X } from \"./models\";",
            "export type * as Ns from \"std/types\";",
            "export * from \"./models\"",
        ] {
            let parsed = tsp_syntax::parse(SourceId(0), source);
            assert!(
                !parsed.diagnostics.has_errors(),
                "unexpected diagnostics for {source:?}: {:?}",
                parsed.diagnostics
            );
            let (decl_span, literal) = match &parsed.file.items[0] {
                ModuleItem::Import(declaration) => (declaration.span, declaration.source.as_str()),
                ModuleItem::Export(declaration) => {
                    let literal = match &declaration.kind {
                        ExportKind::Named(_, Some(literal)) | ExportKind::All(_, literal) => {
                            literal.as_str()
                        }
                        other => panic!("unexpected export kind for {source:?}: {other:?}"),
                    };
                    (declaration.span, literal)
                }
                other => panic!("unexpected module item for {source:?}: {other:?}"),
            };
            let span = module_specifier_span(decl_span, literal)
                .unwrap_or_else(|| panic!("missing module specifier span for {source:?}"));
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
}
