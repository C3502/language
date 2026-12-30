//! Two-layer declaration ↔ implementation linking for `.d.tsp` files.
//!
//! A declaration file (`foo.d.tsp`) describes the public contract of an
//! implementation module (`foo.tsp`). The compiler links each top-level
//! declaration in the declaration file to the matching declaration in the
//! implementation module, either through an explicit `@Implementation(path,
//! symbol?)` annotation or through an implicit association. The default
//! association prefers the `source` paired with a layered `exports: { types,
//! source }` entry in the owning package's `tsp.json`, and falls back to the
//! same-directory same-stem `foo.tsp` file. This module validates those links
//! and records them on the [`TypeCheckResult`] for later passes (code
//! generation, tree shaking, macro expansion, and editor secondary navigation).

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::Annotation;

use crate::check::TypeCheckResult;
use crate::module_graph::{LinkMode, ModuleId};
use crate::symbol::SymbolId;
use crate::ty::TypeWorld;
use crate::NameAnalysis;

use collect::{DeclKind, TopLevelDecl};

mod collect;
mod signature;
#[cfg(test)]
mod tests;
mod verify;

/// One resolved link from a declaration in a `.d.tsp` file to its backing
/// declaration in a `.tsp` implementation module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImplementationLink {
    /// Module containing the declaration file.
    pub decl_module: ModuleId,
    /// Declared symbol in `decl_module`.
    pub decl_symbol: SymbolId,
    /// Span of the declaration in the `.d.tsp` file.
    pub decl_span: Span,
    /// Module containing the implementation declaration.
    pub target_module: ModuleId,
    /// Symbol of the implementation declaration.
    pub target_symbol: SymbolId,
    /// Span of the matched implementation declaration. For function overloads,
    /// this is the matched overload rather than the first overload of the name.
    pub target_span: Span,
    /// `true` when the link comes from an explicit `@Implementation`
    /// annotation; `false` for the implicit default link (paired
    /// `exports.source`, or same-directory same-stem `foo.tsp`).
    pub explicit: bool,
}

/// Validates `@Implementation` usage and builds the declaration/implementation
/// link table for every non-stdlib `.d.tsp` module in `analysis`.
pub(crate) fn check_implementation_links(
    analysis: &NameAnalysis,
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
) {
    let Some(implementation) = implementation_symbol(analysis) else {
        return;
    };
    let mut linker = Linker {
        analysis,
        world,
        checked,
        implementation,
        used_targets: HashSet::new(),
    };
    // Local static validation of `@Implementation` stays active in every
    // link mode: using it in a plain `.tsp` and malformed arguments are
    // declaration-layer errors. Resolving and validating the target module
    // needs the `.tsp` layer, which contract-only mode never loads.
    linker.report_invalid_usages();
    if analysis.modules.link_mode == LinkMode::FullImplementation {
        linker.build_links();
    }
}

/// Looks up the canonical `Implementation` annotation symbol exported by `std`.
fn implementation_symbol(analysis: &NameAnalysis) -> Option<SymbolId> {
    let exports = analysis.symbols.module_exports(analysis.modules.std)?;
    let target = exports.named.get("Implementation")?;
    target.value.or(target.ty)
}

struct Linker<'a> {
    analysis: &'a NameAnalysis,
    world: &'a mut TypeWorld,
    checked: &'a mut TypeCheckResult,
    implementation: SymbolId,
    /// Target function spans already claimed by one source overload, keyed by
    /// `(decl_module, decl_symbol, target_module, target_span)`.
    used_targets: HashSet<(ModuleId, SymbolId, ModuleId, Span)>,
}

impl Linker<'_> {
    fn is_implementation_annotation(&self, annotation: &Annotation) -> bool {
        self.analysis.span_refs.get(&annotation.name.span).copied() == Some(self.implementation)
    }

    fn error(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: Span,
        label: &'static str,
    ) {
        let message = message.into();
        self.checked.diagnostics.push(
            Diagnostic::error(message)
                .with_code(code)
                .with_primary(span, label),
        );
    }

    fn warning(&mut self, message: impl Into<String>, span: Span, label: &'static str) {
        self.checked
            .diagnostics
            .push(Diagnostic::warning(message.into()).with_primary(span, label));
    }

    /// Validates `decl` against `target_symbol` and returns the target span to
    /// link when the pairing is sound enough to record.
    fn check_declaration(
        &mut self,
        decl: &TopLevelDecl<'_>,
        target_symbol: SymbolId,
    ) -> Option<Span> {
        let target = self.analysis.symbols.symbol(target_symbol);
        let target_kind = target.kind;
        let target_span = target.decl_span;
        match &decl.kind {
            DeclKind::Function(function) => {
                self.check_function_link(decl, function, target_symbol, target_kind)
            }
            DeclKind::Class(class) => {
                self.check_class_link(decl, class, target_symbol, target_kind)
            }
            DeclKind::Interface(interface) => {
                self.check_interface_link(decl, interface, target_symbol, target_kind)
            }
            DeclKind::Enum(enumeration) => {
                self.check_enum_link(decl, enumeration, target_symbol, target_kind)
            }
            DeclKind::Namespace(namespace) => {
                self.check_namespace_link(decl, namespace, target_symbol, target_kind)
            }
            DeclKind::Macro(macro_declaration) => {
                self.check_macro_link(decl, macro_declaration, target_symbol, target_kind)
            }
            DeclKind::Variable { kind, ty } => {
                self.check_variable_link(decl, *kind, *ty, target_symbol, target_kind)
            }
            DeclKind::Annotation => {
                self.check_type_like_link(decl, target_symbol, target_kind, "annotation")
            }
            DeclKind::TypeAlias | DeclKind::TypeBlock => {
                self.check_type_like_link(decl, target_symbol, target_kind, "type")
            }
            DeclKind::Default => Some(target_span),
        }
    }
}
