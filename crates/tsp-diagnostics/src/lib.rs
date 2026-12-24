//! Diagnostics primitives for the TSP compiler.
//!
//! This crate has no external dependencies and provides:
//! - [`Span`], [`SourceId`], and [`LineCol`] for source locations.
//! - [`SourceMap`] for loading files and mapping byte offsets to lines/columns.
//! - [`Diagnostic`], [`Label`], and [`DiagnosticBag`] for reporting issues.
//! - [`render_diagnostic`] and [`render_all`] for rustc-like plain-text output.

mod diagnostic;
mod render;
mod source_map;
mod span;

pub use diagnostic::{Diagnostic, DiagnosticBag, Label, Severity};
pub use render::{render_all, render_diagnostic};
pub use source_map::{SourceFile, SourceMap};
pub use span::{LineCol, SourceId, Span};
