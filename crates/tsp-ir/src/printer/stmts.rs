//! Statement and assignment-target formatting for the Core IR dump.
//!
//! Input: lowered core statements and an indentation level.
//! Output: readable statement text appended to the shared output buffer.

use super::*;
use crate::ir::{CoreStmt, CoreTarget};

pub(super) fn format_stmts(out: &mut String, stmts: &[CoreStmt], indent: usize) {
    let pad = "  ".repeat(indent);
    for stmt in stmts {
        match stmt {
            CoreStmt::Let {
                local,
                name,
                mutable,
                ty,
                init,
            } => {
                let keyword = if *mutable { "let" } else { "const" };
                let init = init
                    .as_ref()
                    .map(|value| format!(" = {}", format_expr(value)))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "{pad}{keyword} {} {name}: {}{init}",
                    local_name(*local),
                    type_name(*ty)
                );
            }
            CoreStmt::Assign { target, value } => {
                let _ = writeln!(
                    out,
                    "{pad}{} = {}",
                    format_target(target),
                    format_expr(value)
                );
            }
            CoreStmt::Expr(expr) => {
                let _ = writeln!(out, "{pad}expr {}", format_expr(expr));
            }
            CoreStmt::Block(stmts) => {
                let _ = writeln!(out, "{pad}block {{");
                format_stmts(out, stmts, indent + 1);
                let _ = writeln!(out, "{pad}}}");
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let _ = writeln!(out, "{pad}if {} {{", format_expr(cond));
                format_stmts(out, then_branch, indent + 1);
                if else_branch.is_empty() {
                    let _ = writeln!(out, "{pad}}}");
                } else {
                    let _ = writeln!(out, "{pad}}} else {{");
                    format_stmts(out, else_branch, indent + 1);
                    let _ = writeln!(out, "{pad}}}");
                }
            }
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => {
                let condition = cond
                    .as_ref()
                    .map(|value| format!(" while {}", format_expr(value)))
                    .unwrap_or_default();
                let _ = writeln!(out, "{pad}loop loop#{}:{condition} {{", id.0);
                format_stmts(out, body, indent + 1);
                if !step.is_empty() {
                    let _ = writeln!(out, "{pad}  step {{");
                    format_stmts(out, step, indent + 2);
                    let _ = writeln!(out, "{pad}  }}");
                }
                let _ = writeln!(out, "{pad}}}");
            }
            CoreStmt::Break(target) => {
                let _ = writeln!(out, "{pad}break{}", format_loop_target(*target));
            }
            CoreStmt::Continue(target) => {
                let _ = writeln!(out, "{pad}continue{}", format_loop_target(*target));
            }
            CoreStmt::Try {
                body,
                catch_local,
                catch_body,
                finally_body,
                effect,
                disposal: _,
            } => {
                if let Some(effect) = effect {
                    let _ = writeln!(
                        out,
                        "{pad}try-effect({}{}) {} {{",
                        if effect.is_async { "async " } else { "" },
                        format_expr(&effect.body),
                        local_name(effect.result)
                    );
                    let _ = writeln!(out, "{pad}  // {} handler clause(s)", effect.clauses.len());
                    let _ = writeln!(out, "{pad}}}");
                } else {
                    let _ = writeln!(out, "{pad}try {{");
                    format_stmts(out, body, indent + 1);
                    if let Some((local, name)) = catch_local {
                        let _ = writeln!(out, "{pad}}} catch {} {name} {{", local_name(*local));
                        format_stmts(out, catch_body, indent + 1);
                    }
                    if finally_body.is_empty() {
                        let _ = writeln!(out, "{pad}}}");
                    } else {
                        let _ = writeln!(out, "{pad}}} finally {{");
                        format_stmts(out, finally_body, indent + 1);
                        let _ = writeln!(out, "{pad}}}");
                    }
                }
            }
            CoreStmt::Return(value) => {
                let value = value
                    .as_ref()
                    .map(|value| format!(" {}", format_expr(value)))
                    .unwrap_or_default();
                let _ = writeln!(out, "{pad}return{value}");
            }
            CoreStmt::Throw(value) => {
                let _ = writeln!(out, "{pad}throw {}", format_expr(value));
            }
            CoreStmt::Trap { message, .. } => {
                let _ = writeln!(out, "{pad}trap {message:?}");
            }
        }
    }
}

pub(super) fn format_target(target: &CoreTarget) -> String {
    match target {
        CoreTarget::Local(local) => format!("local {}", local.0),
        CoreTarget::Global(global) => format!("global {}", global.0),
        CoreTarget::Member { object, member } => {
            format!("({}).{member}", format_expr(object))
        }
        CoreTarget::Index { object, index } => {
            format!("({})[{}]", format_expr(object), format_expr(index))
        }
    }
}

pub(super) fn format_loop_target(target: Option<crate::ir::LoopId>) -> String {
    target
        .map(|id| format!(" loop#{}", id.0))
        .unwrap_or_default()
}
