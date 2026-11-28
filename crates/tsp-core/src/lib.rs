#![forbid(unsafe_code)]

mod annotations;
pub mod ast;
pub mod check;
pub mod diagnostic;
pub mod lexer;
pub mod parser;
pub mod resolve;
pub mod span;
mod validation;

pub use check::{check, CheckDiagnostic, CheckPhase, CheckResult};
pub use diagnostic::Diagnostic;
pub use parser::{parse, parse_syntax, validate_source};
pub use resolve::{resolve, resolve_source, Resolution};
pub use span::Span;
