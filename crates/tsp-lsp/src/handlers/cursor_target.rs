//! Shared cursor-target precedence ladder.
//!
//! Hover, definition, semantic tokens, references, and rename must agree on
//! which declaration the cursor denotes. This module owns that ladder:
//! import specifier, member/call target, declaration, annotation, and the
//! lexical symbol fallback. The two consumers differ in a few deliberate
//! ways; [`CursorTargetFlavor`] spells those differences out instead of
//! forking the ladder.

use tsp_diagnostics::{SourceId, Span};
use tsp_sema::{ModuleId, SemanticModel, SymbolId};

use crate::handlers::ast_index::{ImportSite, ModuleIndex, ModuleIndexCache};
use crate::handlers::macro_symbols;
use crate::handlers::members::{self, word_bytes, ResolvedMemberTarget};

/// The declaration category selected by [`resolve_cursor_target`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorTargetKind {
    /// An imported binding resolved through the module export table.
    Import { symbol: SymbolId },
    /// A member access, call, or qualified enum-pattern target.
    Member,
    /// A declaration name directly under the cursor.
    Declaration,
    /// An `@annotation` or `@macro` reference.
    Annotation { symbol: SymbolId },
    /// A lexical symbol fallback.
    Symbol { symbol: SymbolId },
    /// The `this` keyword bound to the enclosing class or interface.
    This,
    /// The `super` keyword bound to the parent class in an `extends` clause.
    Super,
}

/// One resolved declaration target plus the authored span under the cursor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CursorTarget {
    pub(crate) target: ResolvedMemberTarget,
    pub(crate) kind: CursorTargetKind,
    pub(crate) span: Span,
}

/// Which consumer's precedence rules apply to the shared ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorTargetFlavor {
    /// Hover, definition, and semantic tokens: `this`/`super` lead, import
    /// bindings participate in the lexical fallback, and an unresolved member
    /// property never falls through to a bare-name symbol.
    SemanticPosition,
    /// References and rename: import specifiers lead the ladder, `this` and
    /// `super` are not standalone declaration targets, and unresolved members
    /// may fall through to the lexical fallback.
    References,
}

/// Resolves the declaration under `offset` using the shared precedence ladder.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_cursor_target<'a>(
    model: &'a SemanticModel,
    cache: &ModuleIndexCache,
    module: ModuleId,
    source_id: SourceId,
    index: &ModuleIndex<'a>,
    text: &str,
    offset: u32,
    flavor: CursorTargetFlavor,
) -> Option<CursorTarget> {
    let from_symbol = |symbol| members::resolve_symbol_target(model, cache, symbol, None);
    let word_span = || {
        let bytes = word_bytes(text, offset);
        Span::new(source_id, bytes.start, bytes.end)
    };

    if flavor == CursorTargetFlavor::SemanticPosition {
        if let Some(span) = index.this_span_at(offset) {
            let owner = index.enclosing_owner_at(offset)?;
            return Some(CursorTarget {
                target: ResolvedMemberTarget {
                    source_id,
                    name_span: owner.name_span,
                },
                kind: CursorTargetKind::This,
                span,
            });
        }
        if let Some(span) = index.super_span_at(offset) {
            let extends = index.enclosing_owner_at(offset)?.extends_span()?;
            let symbol = model.symbol_at(source_id, extends.start)?;
            return Some(CursorTarget {
                target: from_symbol(symbol)?,
                kind: CursorTargetKind::Super,
                span,
            });
        }
    } else if let Some(site) = index.import_specifier_at(offset) {
        if let Some(symbol) = import_symbol(model, module, site) {
            if let Some(target) = from_symbol(symbol) {
                return Some(CursorTarget {
                    target,
                    kind: CursorTargetKind::Import { symbol },
                    span: site.specifier.name.span,
                });
            }
        }
    }

    if let Some(target) = members::resolve_member_target(model, cache, index, module, offset) {
        let span = index
            .member_at(offset)
            .map(|site| site.property.span)
            .unwrap_or_else(word_span);
        return Some(CursorTarget {
            target,
            kind: CursorTargetKind::Member,
            span,
        });
    }
    if flavor == CursorTargetFlavor::SemanticPosition && index.member_at(offset).is_some() {
        // Never let an unresolved property bind to an unrelated bare name.
        return None;
    }
    // `catch (Eff.op(...), resume)` names the operation without a call
    // expression, so the syntax index has no member site for it. Type checking
    // records the resolved operation symbol against the operation span.
    if let Some(symbol) = model
        .checked()
        .effect_catch_operations
        .get(&word_span())
        .copied()
    {
        if let Some(target) = from_symbol(symbol) {
            return Some(CursorTarget {
                target,
                kind: CursorTargetKind::Symbol { symbol },
                span: word_span(),
            });
        }
    }
    if let Some(entry) = index.decl_at(offset) {
        return Some(CursorTarget {
            target: ResolvedMemberTarget {
                source_id,
                name_span: entry.name_span,
            },
            kind: CursorTargetKind::Declaration,
            span: entry.name_span,
        });
    }
    if let Some(annotation) = macro_symbols::annotation_at(text, source_id, offset) {
        if let Some(symbol) = macro_symbols::annotation_symbol(model, module, annotation.name) {
            if let Some(target) = from_symbol(symbol) {
                return Some(CursorTarget {
                    target,
                    kind: CursorTargetKind::Annotation { symbol },
                    span: annotation.full_span,
                });
            }
        }
    }
    let symbol = match flavor {
        CursorTargetFlavor::SemanticPosition => {
            members::symbol_at_checked(model, index, source_id, text, offset).or_else(|| {
                let site = index.import_specifier_at(offset)?;
                import_symbol(model, module, site)
            })
        }
        CursorTargetFlavor::References => {
            members::symbol_at_checked(model, index, source_id, text, offset)
        }
    }?;
    Some(CursorTarget {
        target: from_symbol(symbol)?,
        kind: CursorTargetKind::Symbol { symbol },
        span: word_span(),
    })
}

fn import_symbol(
    model: &SemanticModel,
    module: ModuleId,
    site: &ImportSite<'_>,
) -> Option<SymbolId> {
    members::import_binding_symbol(
        model,
        module,
        unquote(site.source),
        &site.specifier.name.name,
    )
}

fn unquote(text: &str) -> &str {
    text.trim_matches(['"', '\''])
}
