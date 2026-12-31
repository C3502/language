//! Loop emission.

use tsp_ir::{CoreExpr, CoreStmt, LoopId};

use super::CEmitter;
use crate::emit::ControlFrame;

impl CEmitter<'_> {
    pub(super) fn emit_loop(
        &mut self,
        id: LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) {
        let uid = self.loop_counter;
        self.loop_counter += 1;
        let cond_label = format!("tsp_loop_{uid}_cond");
        let break_label = format!("tsp_loop_{uid}_break");
        let continue_label = format!("tsp_loop_{uid}_continue");
        self.frames.push(ControlFrame::Loop {
            id,
            uid,
            break_label: break_label.clone(),
            continue_label: continue_label.clone(),
            break_used: false,
            continue_used: false,
        });

        let head_code = match cond {
            Some(cond_expr) => self.capture_output(|this| {
                let temp = this.alloc_temp();
                this.emit_expr(cond_expr, temp);
                this.line(&format!(
                    "if (!tsp_truthy_inline(slots[{temp}])) {{ goto {break_label}; }}"
                ));
            }),
            None => String::new(),
        };
        let body_code = self.capture_output(|this| {
            for stmt in body {
                this.emit_stmt(stmt);
            }
        });
        let step_code = self.capture_output(|this| {
            for stmt in step {
                this.emit_stmt(stmt);
            }
        });

        let (break_used, continue_used) = match self.frames.pop() {
            Some(ControlFrame::Loop {
                break_used,
                continue_used,
                ..
            }) => (break_used, continue_used),
            _ => (false, false),
        };

        self.line(&format!("{cond_label}: ;"));
        self.out.push_str(&head_code);
        self.out.push_str(&body_code);
        if continue_used {
            self.line(&format!("{continue_label}: ;"));
        }
        self.out.push_str(&step_code);
        self.line(&format!("goto {cond_label};"));
        if cond.is_some() || break_used {
            self.line(&format!("{break_label}: ;"));
        }
    }
}
