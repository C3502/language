//! Shared semantic-model preparation and Core IR compilation pipeline.
//!
//! This is the one place where a checked [`SemanticModel`] is expanded,
//! diagnostics are normalized back to authored sources, and the model is
//! lowered to [`CoreProgram`].  Backends and command front ends can either use
//! the convenience [`CompileSession::compile`] path or retain a prepared model
//! for diagnostics before choosing a backend.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, SourceMap};
use tsp_sema::SemanticModel;

use tsp_ir::{lower_program, CoreProgram};
use tsp_macro::{expand_model, has_user_macros, ExpandedModel};

/// A cooperative cancellation result from the front end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The caller's interrupt flag was set between compiler stages.
    Interrupted,
}

/// The semantic model after optional macro expansion, together with its
/// expansion provenance and coordinate-aware diagnostic helpers.
#[derive(Clone)]
pub struct PreparedModel {
    expanded: ExpandedModel,
    had_user_macros: bool,
}

impl PreparedModel {
    fn new(expanded: ExpandedModel, had_user_macros: bool) -> Self {
        Self {
            expanded,
            had_user_macros,
        }
    }

    /// Returns the prepared (possibly macro-expanded) semantic model.
    pub fn model(&self) -> &SemanticModel {
        &self.expanded.model
    }

    /// Consumes the prepared result and returns its semantic model.
    pub fn into_model(self) -> SemanticModel {
        self.expanded.model
    }

    /// Whether the original input declared any user macros.
    ///
    /// This is intentionally recorded before expansion because an expanded
    /// model may still contain the macro declarations themselves.
    pub fn had_user_macros(&self) -> bool {
        self.had_user_macros
    }

    /// Whether expansion or the final semantic model reported an error.
    pub fn has_errors(&self) -> bool {
        self.expanded.has_errors()
    }

    /// Expansion diagnostics, already normalized to raw authored sources.
    pub fn expansion_diagnostics(&self) -> &[Diagnostic] {
        &self.expanded.diagnostics
    }

    /// Final semantic diagnostics in the expanded model's coordinates.
    pub fn model_diagnostics(&self) -> Vec<Diagnostic> {
        self.expanded.model.diagnostics()
    }

    /// All expansion and semantic diagnostics mapped to raw authored sources.
    pub fn all_diagnostics_in_raw_coordinates(&self) -> Vec<Diagnostic> {
        self.expanded.all_diagnostics_in_raw_coordinates()
    }

    /// Maps diagnostics from the prepared model's coordinates to raw sources.
    pub fn map_diagnostics_to_raw(
        &self,
        diagnostics: impl IntoIterator<Item = Diagnostic>,
    ) -> Vec<Diagnostic> {
        self.expanded.map_diagnostics_to_raw(diagnostics)
    }

    /// Returns lowering diagnostics in the prepared model's coordinate space.
    ///
    /// This is the form used by the CLI's semantic-diagnostic group. When
    /// macros were expanded, [`Self::lowering_diagnostics`] provides the same
    /// diagnostics normalized to the original authored files.
    pub fn lowering_diagnostics_in_model_coordinates(
        &self,
        program: &CoreProgram,
    ) -> DiagnosticBag {
        let mut diagnostics = DiagnosticBag::new();
        diagnostics.extend(program.diagnostics.iter().cloned());
        diagnostics
    }

    /// Returns lowering diagnostics normalized to raw authored sources.
    pub fn lowering_diagnostics(&self, program: &CoreProgram) -> DiagnosticBag {
        let diagnostics = self
            .lowering_diagnostics_in_model_coordinates(program)
            .into_vec();
        let mut normalized = DiagnosticBag::new();
        if self.had_user_macros {
            normalized.extend(self.map_diagnostics_to_raw(diagnostics));
        } else {
            normalized.extend(diagnostics);
        }
        normalized
    }

    /// Returns diagnostics relevant to a successful backend code-generation
    /// pass: expansion diagnostics followed by normalized lowering
    /// diagnostics. Semantic-model diagnostics are exposed separately because
    /// the existing backends intentionally report them at their own entry
    /// points.
    pub fn codegen_diagnostics(&self, program: &CoreProgram) -> DiagnosticBag {
        let mut diagnostics = DiagnosticBag::new();
        diagnostics.extend(self.expansion_diagnostics().iter().cloned());
        diagnostics.extend(self.lowering_diagnostics(program).iter().cloned());
        diagnostics
    }

    /// Returns the source map matching [`Self::codegen_diagnostics`].
    pub fn codegen_sources(&self) -> &SourceMap {
        if self.had_user_macros {
            self.raw_sources()
        } else {
            self.sources()
        }
    }

    /// Returns the C backend's legacy diagnostic set. In the no-macro path,
    /// semantic-model diagnostics are appended when the model itself has
    /// errors; macro diagnostics are already normalized by expansion.
    pub fn c_codegen_diagnostics(&self, program: &CoreProgram) -> DiagnosticBag {
        let mut diagnostics = self.codegen_diagnostics(program);
        if !self.had_user_macros && self.model().has_errors() {
            diagnostics.extend(self.model_diagnostics());
        }
        diagnostics
    }

    /// Source map for raw authored files.
    pub fn raw_sources(&self) -> &SourceMap {
        self.expanded.raw_sources()
    }

    /// Source map for the prepared semantic model.
    pub fn sources(&self) -> &SourceMap {
        self.expanded.model.sources()
    }
}

/// A lowered Core program paired with the exact prepared model and normalized
/// diagnostics that produced it.
pub struct CompiledProgram {
    /// Lowered Core IR.
    pub program: CoreProgram,
    /// Prepared semantic model used for lowering and backend metadata.
    pub prepared: PreparedModel,
    /// Expansion plus lowering diagnostics in raw authored coordinates.
    pub diagnostics: DiagnosticBag,
    /// Lowering-only diagnostics in raw authored coordinates.
    pub lowering_diagnostics: DiagnosticBag,
    /// Lowering-only diagnostics in the prepared model's coordinates.
    pub lowering_diagnostics_in_model_coordinates: DiagnosticBag,
}

impl CompiledProgram {
    /// Returns the prepared semantic model.
    pub fn model(&self) -> &SemanticModel {
        self.prepared.model()
    }

    /// Returns whether the prepared semantic model or lowering reported an
    /// error.
    pub fn has_errors(&self) -> bool {
        self.prepared.has_errors() || self.diagnostics.has_errors()
    }

    /// Returns the C backend's legacy diagnostic set.
    pub fn c_codegen_diagnostics(&self) -> DiagnosticBag {
        self.prepared.c_codegen_diagnostics(&self.program)
    }

    /// Returns all diagnostics that must prevent backend code generation.
    pub fn full_diagnostics(&self) -> DiagnosticBag {
        let mut diagnostics = DiagnosticBag::new();
        if self.prepared.had_user_macros() {
            diagnostics.extend(self.prepared.all_diagnostics_in_raw_coordinates());
            diagnostics.extend(self.lowering_diagnostics.iter().cloned());
        } else {
            diagnostics.extend(self.prepared.model_diagnostics());
            diagnostics.extend(self.diagnostics.iter().cloned());
        }
        diagnostics
    }

    /// Returns the source map matching normalized code-generation
    /// diagnostics.
    pub fn codegen_sources(&self) -> &SourceMap {
        self.prepared.codegen_sources()
    }
}

/// Coordinates semantic preparation, macro expansion, lowering, and optional
/// cooperative interruption.
enum InterruptFlag<'a> {
    Borrowed(&'a AtomicBool),
}

pub struct CompileSession<'a> {
    model: SemanticModel,
    interrupt: Option<InterruptFlag<'a>>,
    prepared: Option<PreparedModel>,
}

impl<'a> CompileSession<'a> {
    /// Creates a session without an interrupt flag.
    pub fn new(model: &SemanticModel) -> Self {
        Self {
            model: model.clone(),
            interrupt: None,
            prepared: None,
        }
    }

    /// Creates a session that polls `interrupt` between front-end stages.
    pub fn with_interrupt(model: &SemanticModel, interrupt: Option<&'a Arc<AtomicBool>>) -> Self {
        Self {
            model: model.clone(),
            interrupt: interrupt.map(|flag| InterruptFlag::Borrowed(flag.as_ref())),
            prepared: None,
        }
    }

    /// Creates a session that observes a caller-owned atomic flag directly.
    pub fn with_atomic_interrupt(model: &SemanticModel, interrupt: Option<&'a AtomicBool>) -> Self {
        Self {
            model: model.clone(),
            interrupt: interrupt.map(InterruptFlag::Borrowed),
            prepared: None,
        }
    }

    /// Creates a session from a model that has already been prepared.
    ///
    /// This is used by front ends that need to inspect expansion diagnostics
    /// before handing the same expanded snapshot to a backend. No macro
    /// expansion is performed by this constructor.
    pub fn from_prepared(prepared: PreparedModel) -> Self {
        Self::from_prepared_with_interrupt(prepared, None)
    }

    /// Creates a prepared-model session with cooperative interruption.
    pub fn from_prepared_with_interrupt(
        prepared: PreparedModel,
        interrupt: Option<&'a Arc<AtomicBool>>,
    ) -> Self {
        let model = prepared.model().clone();
        Self {
            model,
            interrupt: interrupt.map(|flag| InterruptFlag::Borrowed(flag.as_ref())),
            prepared: Some(prepared),
        }
    }

    /// Returns whether the session's interrupt flag is set.
    pub fn is_interrupted(&self) -> bool {
        self.interrupt.as_ref().is_some_and(|flag| match flag {
            InterruptFlag::Borrowed(flag) => flag.load(Ordering::SeqCst),
        })
    }

    /// Expands the input model once and returns the cached prepared result.
    ///
    /// Calling this method repeatedly never re-runs macro expansion.
    pub fn prepare_for_codegen(&mut self) -> Result<&PreparedModel, CompileError> {
        if self.prepared.is_none() {
            self.check_interrupt()?;
            let had_user_macros = has_user_macros(&self.model);
            let expanded = expand_model(&self.model);
            self.check_interrupt()?;
            self.prepared = Some(PreparedModel::new(expanded, had_user_macros));
        }
        self.prepared.as_ref().ok_or(CompileError::Interrupted)
    }

    /// Returns the cached prepared model, if preparation has already run.
    pub fn prepared(&self) -> Option<&PreparedModel> {
        self.prepared.as_ref()
    }

    /// Extracts the prepared model without running another expansion.
    pub fn into_prepared(self) -> Option<PreparedModel> {
        self.prepared
    }

    /// Lowers the cached prepared model, checking for interruption around the
    /// lowering stage.
    pub fn lower_prepared(&mut self) -> Result<CoreProgram, CompileError> {
        self.prepare_for_codegen()?;
        self.check_interrupt()?;
        let program = {
            let prepared = self.prepared.as_ref().expect("prepared above");
            lower_program(prepared.model())
        };
        self.check_interrupt()?;
        Ok(program)
    }

    /// Runs preparation and lowering once, returning an owned compiled result.
    pub fn compile(mut self) -> Result<CompiledProgram, CompileError> {
        self.prepare_for_codegen()?;
        self.check_interrupt()?;
        let prepared = self.prepared.take().expect("prepared above");
        let program = lower_program(prepared.model());
        self.check_interrupt()?;
        let lowering_diagnostics_in_model_coordinates =
            prepared.lowering_diagnostics_in_model_coordinates(&program);
        let lowering_diagnostics = prepared.lowering_diagnostics(&program);
        let diagnostics = prepared.codegen_diagnostics(&program);
        Ok(CompiledProgram {
            program,
            prepared,
            diagnostics,
            lowering_diagnostics,
            lowering_diagnostics_in_model_coordinates,
        })
    }

    fn check_interrupt(&self) -> Result<(), CompileError> {
        if self.is_interrupted() {
            Err(CompileError::Interrupted)
        } else {
            Ok(())
        }
    }
}
