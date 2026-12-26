//! AST filtering and conditional-implementation selection.
//!
//! This module implements the early, syntax-only phase of conditional
//! compilation. It walks a parsed [`SourceFile`], removes every import,
//! declaration, member, and statement whose `@Platform`, `@Architecture`, or
//! `@Evaluation` condition does not match the active [`CompilationTarget`], and
//! resolves competing implementations of the same signature by strict
//! condition-set containment.

mod annotations;
mod ast;
mod evaluate;
mod members;
mod signature;
mod specificity;

use std::collections::{HashMap, HashSet};

use annotations::span_with_annotations;
use evaluate::{collect_aliases, evaluate_annotations};
use specificity::shadowed_active_target;

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::{Annotation, SourceFile};

use super::{
    ArchitectureTarget, CompilationTarget, ConditionSet, EvaluationPhase, InactiveRegion,
    PlatformTarget,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Dimension {
    Platform,
    Architecture,
    Evaluation,
}

#[derive(Default)]
struct AliasMap {
    macros: HashMap<String, Dimension>,
    enums: HashMap<String, Dimension>,
    namespace: Option<String>,
    /// Local declaration names that shadow built-in conditional macro or
    /// target-enum names. Built-ins are matched by declaration identity, so a
    /// user `function Platform` or `enum PlatformTarget` must never be
    /// mistaken for the standard library conditional macros.
    shadowed: HashSet<String>,
}

/// Removes conditionally inactive items and resolves conditional
/// implementations for `target`.
pub fn filter_source_file(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag) {
    let (ast, diagnostics, _) = filter_source_file_with_inactive(ast, target);
    (ast, diagnostics)
}

/// Filters `ast` for `target` and also returns every excluded source region
/// together with a representative target where that region is active.
pub fn filter_source_file_with_inactive(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    filter_source_file_inner(ast, target, false)
}

/// Filters an ambient declaration file (`.d.tsp`).
///
/// Declaration files describe APIs rather than executable code, so their
/// unannotated declarations are available in every evaluation phase.
pub fn filter_declaration_file_with_inactive(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    filter_source_file_inner(ast, target, true)
}

fn filter_source_file_inner(
    ast: &SourceFile,
    target: CompilationTarget,
    declaration_file: bool,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    let aliases = collect_aliases(ast);
    let mut context = FilterContext {
        target,
        aliases,
        declaration_file,
        diagnostics: DiagnosticBag::new(),
        inactive: Vec::new(),
    };
    let items = context.filter_module_items(&ast.items);
    let filtered = SourceFile {
        source: ast.source,
        items,
        span: ast.span,
    };
    (filtered, context.diagnostics, context.inactive)
}

struct FilterContext {
    target: CompilationTarget,
    aliases: AliasMap,
    declaration_file: bool,
    diagnostics: DiagnosticBag,
    inactive: Vec<InactiveRegion>,
}

/// Information used to group conditional implementations in one scope.
struct GroupInfo {
    name: String,
    /// Normalized full signature: generic parameters and bounds, parameter
    /// types, return type, async/generator nature, and access/static/optional
    /// modifiers. Implementations only compete when their full signatures
    /// agree.
    signature: String,
    condition: ConditionSet,
    conditional: bool,
    span: Span,
}

/// Outcome of specificity selection for one item or member.
#[derive(Copy, Clone, Debug)]
enum KeepDecision {
    /// The item stays in the filtered scope.
    Keep,
    /// The item is excluded; `Some(condition)` is the unique more specific
    /// winner's condition, `None` means the group was ambiguous.
    Inactive(Option<ConditionSet>),
}

impl FilterContext {
    fn evaluate_annotations(
        &mut self,
        annotations: &[Annotation],
        all_phases: bool,
    ) -> (ConditionSet, bool) {
        evaluate_annotations(
            annotations,
            &self.aliases,
            all_phases,
            &mut self.diagnostics,
        )
    }

    fn record_inactive(
        &mut self,
        span: Span,
        annotations: &[Annotation],
        active_target: Option<CompilationTarget>,
    ) {
        self.inactive.push(InactiveRegion {
            span: span_with_annotations(span, annotations),
            active_target,
        });
    }

    fn record_shadowed(
        &mut self,
        span: Span,
        annotations: &[Annotation],
        condition: Option<ConditionSet>,
        winner: Option<ConditionSet>,
    ) {
        let active_target =
            condition.and_then(|condition| shadowed_active_target(condition, winner, self.target));
        self.record_inactive(span, annotations, active_target);
    }
}
