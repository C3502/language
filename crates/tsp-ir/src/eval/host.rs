//! Compile-time macro host state shared by the unified evaluator.
//!
//! Input: the active compilation target and the span of the macro call site.
//! Output: macro context target queries and reported diagnostics attached to
//! the evaluation that produced them.

use std::sync::Arc;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_sema::{ArchitectureTarget, CompilationTarget, ModuleId, PlatformTarget, SemanticModel};
use tsp_syntax::ast::SourceFile as SyntaxSourceFile;

/// Immutable source snapshot captured from the module being expanded.
#[derive(Clone, Debug)]
pub(crate) struct SourceFileSnapshot {
    source: tsp_diagnostics::SourceFile,
    syntax: Arc<SyntaxSourceFile>,
    module: Option<ModuleId>,
}

impl SourceFileSnapshot {
    pub(crate) fn new(source: tsp_diagnostics::SourceFile, syntax: Arc<SyntaxSourceFile>) -> Self {
        Self {
            source,
            syntax,
            module: None,
        }
    }

    pub(crate) fn with_module(mut self, module: ModuleId) -> Self {
        self.module = Some(module);
        self
    }

    pub(crate) fn source(&self) -> &tsp_diagnostics::SourceFile {
        &self.source
    }

    pub(crate) fn syntax(&self) -> &SyntaxSourceFile {
        &self.syntax
    }

    pub(crate) fn root_span(&self) -> Span {
        self.syntax.span
    }

    pub(crate) fn shares_syntax_with(&self, syntax: &Arc<SyntaxSourceFile>) -> bool {
        Arc::ptr_eq(&self.syntax, syntax)
    }

    pub(crate) fn module(&self) -> Option<ModuleId> {
        self.module
    }
}

/// Immutable type-checker snapshot and the module used as a default query origin.
#[derive(Clone)]
pub(crate) struct TypeCheckerSnapshot {
    model: Arc<SemanticModel>,
    module: ModuleId,
}

impl std::fmt::Debug for TypeCheckerSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TypeCheckerSnapshot")
            .field("module", &self.module)
            .finish_non_exhaustive()
    }
}

impl TypeCheckerSnapshot {
    pub(crate) fn new(model: Arc<SemanticModel>, module: ModuleId) -> Self {
        Self { model, module }
    }

    pub(crate) fn model(&self) -> &SemanticModel {
        &self.model
    }

    pub(crate) fn module(&self) -> ModuleId {
        self.module
    }

    pub(crate) fn same_model(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.model, &other.model)
    }
}

/// Host state available to a macro expansion running on the unified evaluator.
pub struct MacroHost {
    /// Compilation target exposed through `useMacroContext()`.
    pub target: CompilationTarget,
    /// Span of the macro invocation used as the default diagnostic location.
    pub call_span: Span,
    /// Diagnostics reported through `MacroContext.report()`.
    pub diagnostics: Vec<Diagnostic>,
    /// Source file captured for `MacroContext.getSourceFile()`.
    pub(crate) source_file: Option<Arc<SourceFileSnapshot>>,
    /// Semantic snapshot captured for `MacroContext.getTypeChecker()`.
    pub(crate) type_checker: Option<Arc<TypeCheckerSnapshot>>,
}

impl MacroHost {
    /// Creates an empty host for one macro expansion.
    pub fn new(target: CompilationTarget, call_span: Span) -> Self {
        Self {
            target,
            call_span,
            diagnostics: Vec::new(),
            source_file: None,
            type_checker: None,
        }
    }

    /// Attaches the immutable source snapshot for one expansion.
    pub(crate) fn with_source_file(mut self, source_file: SourceFileSnapshot) -> Self {
        self.source_file = Some(Arc::new(source_file));
        self
    }

    /// Returns the active source snapshot, when this host was built by expansion.
    pub(crate) fn source_file(&self) -> Option<Arc<SourceFileSnapshot>> {
        self.source_file.clone()
    }

    /// Attaches the immutable semantic snapshot for one expansion.
    pub(crate) fn with_type_checker(mut self, type_checker: TypeCheckerSnapshot) -> Self {
        self.type_checker = Some(Arc::new(type_checker));
        self
    }

    /// Returns the active semantic snapshot, when built by expansion.
    pub(crate) fn type_checker(&self) -> Option<Arc<TypeCheckerSnapshot>> {
        self.type_checker.clone()
    }

    /// Records one diagnostic reported by the macro body.
    pub fn report(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// Numeric value of `PlatformTarget` from `std`, matching declaration order.
    pub fn platform_target(&self) -> i64 {
        PlatformTarget::ALL
            .iter()
            .position(|platform| *platform == self.target.platform)
            .map_or(0, |index| index as i64)
    }

    /// Canonical name of the active platform target (`macos`, `linux`, ...).
    pub fn platform_target_name(&self) -> &'static str {
        self.target.platform.as_str()
    }

    /// Numeric value of `ArchitectureTarget` from `std`, matching declaration order.
    pub fn architecture_target(&self) -> i64 {
        ArchitectureTarget::ALL
            .iter()
            .position(|architecture| *architecture == self.target.architecture)
            .map_or(0, |index| index as i64)
    }

    /// Canonical name of the active architecture target (`arm64`, `x64`, ...).
    pub fn architecture_target_name(&self) -> &'static str {
        self.target.architecture.as_str()
    }
}
