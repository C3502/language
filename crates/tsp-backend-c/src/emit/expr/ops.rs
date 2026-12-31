//! Unary, binary, and access operations.

use super::{c_string_literal, CEmitter};
use tsp_ir::{CoreBinaryOp, CoreExpr, CoreExprKind, CoreUnaryOp};

impl CEmitter<'_> {
    pub(super) fn emit_unary(&mut self, op: CoreUnaryOp, operand: &CoreExpr, dest: usize) {
        let operand_temp = self.alloc_temp();
        self.emit_expr(operand, operand_temp);
        let expression = match op {
            CoreUnaryOp::IntNeg => format!("tsp_ineg_inline(slots[{operand_temp}])"),
            CoreUnaryOp::FloatNeg => format!("tsp_fneg_inline(slots[{operand_temp}])"),
            CoreUnaryOp::BoolNot => {
                format!("tsp_bool(!tsp_truthy_inline(slots[{operand_temp}]))")
            }
            CoreUnaryOp::IntBitNot => format!("tsp_bitnot_inline(slots[{operand_temp}])"),
        };
        self.line(&format!("slots[{dest}] = {expression};"));
        self.emit_pending_jump();
    }

    pub(super) fn emit_binary(
        &mut self,
        op: CoreBinaryOp,
        left: &CoreExpr,
        right: &CoreExpr,
        dest: usize,
    ) {
        match op {
            CoreBinaryOp::LogicalAnd => {
                let left_temp = self.alloc_temp();
                self.emit_expr(left, left_temp);
                self.line(&format!("if (!tsp_truthy_inline(slots[{left_temp}])) {{"));
                self.indent += 1;
                self.line(&format!("slots[{dest}] = tsp_bool(false);"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let right_temp = self.alloc_temp();
                self.emit_expr(right, right_temp);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_truthy_inline(slots[{right_temp}]));"
                ));
                self.indent -= 1;
                self.line("}");
                return;
            }
            CoreBinaryOp::LogicalOr => {
                let left_temp = self.alloc_temp();
                self.emit_expr(left, left_temp);
                self.line(&format!("if (tsp_truthy_inline(slots[{left_temp}])) {{"));
                self.indent += 1;
                self.line(&format!("slots[{dest}] = tsp_bool(true);"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let right_temp = self.alloc_temp();
                self.emit_expr(right, right_temp);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_truthy_inline(slots[{right_temp}]));"
                ));
                self.indent -= 1;
                self.line("}");
                return;
            }
            CoreBinaryOp::NullishCoalesce => {
                self.emit_expr(left, dest);
                self.line(&format!("if (tsp_is_nullish(slots[{dest}])) {{"));
                self.indent += 1;
                self.emit_expr(right, dest);
                self.indent -= 1;
                self.line("}");
                return;
            }
            _ => {}
        }

        let left_temp = self.alloc_temp();
        let right_temp = self.alloc_temp();
        self.emit_expr(left, left_temp);
        self.emit_expr(right, right_temp);
        let expression = match op {
            CoreBinaryOp::IntAdd => {
                format!("tsp_iadd_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntSub => {
                format!("tsp_isub_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntMul => {
                format!("tsp_imul_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntDiv => {
                format!("tsp_idiv_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntRem => {
                format!("tsp_irem_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntPow => format!("tsp_ipow(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatAdd => {
                format!("tsp_fadd_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::FloatSub => {
                format!("tsp_fsub_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::FloatMul => {
                format!("tsp_fmul_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::FloatDiv => {
                format!("tsp_fdiv_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::FloatRem => format!("tsp_frem(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatPow => format!("tsp_fpow(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntBitAnd => {
                format!("tsp_bitand_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntBitOr => {
                format!("tsp_bitor_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntBitXor => {
                format!("tsp_bitxor_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntShl => {
                format!("tsp_shl_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntShr => {
                format!("tsp_shr_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntUshr => {
                format!("tsp_ushr_inline(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::StringConcat => {
                format!("tsp_str_concat(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::Eq => {
                format!("tsp_bool(tsp_eq_inline(slots[{left_temp}], slots[{right_temp}]))")
            }
            CoreBinaryOp::Ne => {
                format!("tsp_bool(!tsp_eq_inline(slots[{left_temp}], slots[{right_temp}]))")
            }
            CoreBinaryOp::Lt => format!("tsp_lt_inline(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Le => format!("tsp_le_inline(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Gt => format!("tsp_gt_inline(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Ge => format!("tsp_ge_inline(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::LogicalAnd | CoreBinaryOp::LogicalOr | CoreBinaryOp::NullishCoalesce => {
                // The three short-circuiting operators return early above.
                String::from("tsp_undefined()")
            }
        };
        self.line(&format!("slots[{dest}] = {expression};"));
        self.emit_pending_jump();
    }

    pub(super) fn emit_member_get(
        &mut self,
        object: &CoreExpr,
        member: &str,
        optional: bool,
        dest: usize,
    ) {
        if matches!(object.kind, CoreExprKind::StdBuiltin { .. }) {
            let builtin = self.alloc_temp();
            self.emit_expr(object, builtin);
            self.line(&format!(
                "slots[{dest}] = tsp_builtin_member(slots[{builtin}], {});",
                c_string_literal(member)
            ));
            self.emit_pending_jump();
            return;
        }
        if matches!(object.kind, CoreExprKind::Super) {
            let Some(base) = self.super_base() else {
                self.line(&format!("slots[{dest}] = tsp_undefined();"));
                return;
            };
            let receiver = self.current_self_expr();
            self.line(&format!(
                "slots[{dest}] = tsp_member_get_super({receiver}, &tsp_class_meta_{}, {});",
                base.0,
                c_string_literal(member)
            ));
            self.emit_pending_jump();
            return;
        }
        let object_temp = self.alloc_temp();
        self.emit_expr(object, object_temp);
        if optional {
            self.line(&format!("if (tsp_is_nullish(slots[{object_temp}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        self.line(&format!(
            "slots[{dest}] = tsp_member_get(slots[{object_temp}], {});",
            c_string_literal(member)
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
        self.emit_pending_jump();
    }

    pub(super) fn emit_method_group(
        &mut self,
        object: &CoreExpr,
        slots: &[String],
        optional: bool,
        dest: usize,
    ) {
        let table = self.alloc_temp();
        let slot_count = slots.len();
        let slots = slots
            .iter()
            .map(|slot| c_string_literal(slot))
            .collect::<Vec<_>>()
            .join(", ");
        self.line(&format!(
            "static const char *const overloads_{table}[] = {{ {slots}, NULL }};"
        ));
        let (receiver, base, is_static_super) = if matches!(object.kind, CoreExprKind::Super) {
            let Some(base) = self.super_base() else {
                self.line(&format!("slots[{dest}] = tsp_undefined();"));
                return;
            };
            if self.current_is_static {
                (
                    self.current_self_expr(),
                    format!("&tsp_class_meta_{}", base.0),
                    true,
                )
            } else {
                (
                    self.current_self_expr(),
                    format!("&tsp_class_meta_{}", base.0),
                    false,
                )
            }
        } else {
            let temp = self.alloc_temp();
            self.emit_expr(object, temp);
            (format!("slots[{temp}]"), "NULL".into(), false)
        };
        let helper = if is_static_super {
            "tsp_get_static_method_group"
        } else {
            "tsp_get_method_group"
        };
        let group = format!(
            "{helper}({receiver}, {base}, overloads_{table}, {})",
            slot_count
        );
        let value = if optional {
            format!("tsp_is_nullish({receiver}) ? tsp_undefined() : {group}")
        } else {
            group
        };
        self.line(&format!("slots[{dest}] = {value};"));
        self.emit_pending_jump();
    }

    pub(super) fn emit_index_get(
        &mut self,
        object: &CoreExpr,
        index: &CoreExpr,
        optional: bool,
        dest: usize,
    ) {
        let object_temp = self.alloc_temp();
        self.emit_expr(object, object_temp);
        if optional {
            self.line(&format!("if (tsp_is_nullish(slots[{object_temp}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        let index_temp = self.alloc_temp();
        self.emit_expr(index, index_temp);
        self.line(&format!(
            "slots[{dest}] = tsp_index_get(slots[{object_temp}], slots[{index_temp}]);"
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
        self.emit_pending_jump();
    }
}
