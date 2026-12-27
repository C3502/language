//! Constant and aggregate values.

use super::super::{c_float_literal, c_int_literal};
use super::{args_pointer, c_string_literal, CEmitter};
use tsp_ir::{CoreConst, CoreExpr, FuncId, ITERATOR_RESULT_ENUM, JSON_VALUE_ENUM};

impl CEmitter<'_> {
    pub(super) fn emit_const(&mut self, value: &CoreConst, dest: usize) {
        let rendered = match value {
            CoreConst::Int(number) => format!("tsp_int({})", c_int_literal(*number)),
            CoreConst::Float(bits) => {
                format!("tsp_float({})", c_float_literal(f64::from_bits(*bits)))
            }
            CoreConst::String(text) => format!(
                "tsp_str_from_literal({}, {}u)",
                c_string_literal(text),
                text.len()
            ),
            CoreConst::Bool(true) => "tsp_bool(true)".to_string(),
            CoreConst::Bool(false) => "tsp_bool(false)".to_string(),
            CoreConst::Null => "tsp_null()".to_string(),
            CoreConst::Undefined => "tsp_undefined()".to_string(),
            CoreConst::RegExp { pattern, flags } => format!(
                "tsp_regexp_literal({}, {}, {})",
                c_string_literal(pattern),
                pattern.len(),
                c_string_literal(flags)
            ),
        };
        self.line(&format!("slots[{dest}] = {rendered};"));
    }

    pub(super) fn emit_make_sequence(
        &mut self,
        items: &[CoreExpr],
        dest: usize,
        build: impl FnOnce(u32, &str) -> String,
    ) {
        let count = items.len();
        let base = self.alloc_temps(count);
        for (index, item) in items.iter().enumerate() {
            self.emit_expr(item, base + index);
        }
        let pointer = args_pointer(count, base);
        let expression = build(count as u32, &pointer);
        self.line(&format!("slots[{dest}] = {expression};"));
    }

    pub(super) fn emit_make_closure(
        &mut self,
        func: FuncId,
        captures: &[tsp_ir::LocalId],
        dest: usize,
    ) {
        let target = self.program.function(func);
        let capture_receiver = target.is_some_and(|function| function.lexical_receiver.is_some());
        let count = captures.len() + usize::from(capture_receiver);
        let base = self.alloc_temps(count);
        for (index, capture) in captures.iter().enumerate() {
            let mutable = target
                .and_then(|function| function.captures.get(index))
                .map(|capture| capture.mutable)
                .unwrap_or(false);
            if mutable {
                self.line(&format!("slots[{}] = slots[{}];", base + index, capture.0));
            } else {
                let value = self.local_get_expr(*capture);
                self.line(&format!("slots[{}] = {value};", base + index));
            }
        }
        if capture_receiver {
            let receiver = self.current_self_expr();
            self.line(&format!("slots[{}] = {receiver};", base + captures.len()));
        }
        let pointer = args_pointer(count, base);
        let name = self.func_c_name(func);
        self.line(&format!(
            "slots[{dest}] = tsp_closure_new({name}, {}u, {pointer});",
            count as u32
        ));
    }

    pub(super) fn emit_make_enum(
        &mut self,
        enum_id: tsp_ir::EnumId,
        variant: usize,
        payload: &[CoreExpr],
        dest: usize,
    ) {
        let count = payload.len();
        let base = self.alloc_temps(count);
        for (index, item) in payload.iter().enumerate() {
            self.emit_expr(item, base + index);
        }
        let pointer = args_pointer(count, base);
        let meta = if enum_id == ITERATOR_RESULT_ENUM {
            "&tsp_iterator_result_meta".to_string()
        } else if enum_id == JSON_VALUE_ENUM {
            "&tsp_std_json_value_meta".to_string()
        } else if enum_id == tsp_ir::ORDERING_ENUM {
            "&tsp_std_ordering_meta".to_string()
        } else if enum_id == tsp_ir::MONTH_ENUM {
            "&tsp_std_month_meta".to_string()
        } else if enum_id == tsp_ir::WEEKDAY_ENUM {
            "&tsp_std_weekday_meta".to_string()
        } else if enum_id == tsp_ir::BASE64_ALPHABET_ENUM {
            "&tsp_std_base64_alphabet_meta".to_string()
        } else if enum_id == tsp_ir::TEXT_ENCODING_ENUM {
            "&tsp_std_text_encoding_meta".to_string()
        } else if enum_id == tsp_ir::PROMISE_SETTLED_RESULT_ENUM {
            "&tsp_std_promise_settled_result_meta".to_string()
        } else if enum_id == tsp_ir::SETTLE_MODE_ENUM {
            "&tsp_std_settle_mode_meta".to_string()
        } else {
            format!("&tsp_enum_meta_{}", enum_id.0)
        };
        self.line(&format!(
            "slots[{dest}] = tsp_enum_new({meta}, {}u, {}u, {pointer});",
            variant as u32, count as u32
        ));
    }
}
