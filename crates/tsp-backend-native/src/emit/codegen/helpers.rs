//! Native codegen: value conversion, string and LLVM register helpers.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_value_to_string(
        &mut self,
        val: &str,
        kind: MirValueKind,
    ) -> String {
        match kind {
            MirValueKind::String => val.to_owned(),
            MirValueKind::Unknown => {
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{ptr} = call ptr @tsp_render_unknown(i64 {val})"));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Float => {
                let f = self.bitcast_i64_to_double(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_float_to_string_heap(double {f})"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Int => {
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_int_to_string_heap(i64 {val})"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Boolean => {
                let is_true = self.is_nonzero(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_true}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Null => {
                let is_zero = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_zero} = icmp eq i64 {val}, 0"));
                let as_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_zero}, ptr @.tsp_null_str, ptr {as_ptr}"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Undefined => {
                let is_zero = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_zero} = icmp eq i64 {val}, 0"));
                let as_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = select i1 {is_zero}, ptr @.tsp_undefined_str, ptr {as_ptr}"
                ));
                self.ptrtoint(&ptr)
            }
            MirValueKind::Array => {
                let arr_ptr = self.inttoptr(val);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_array_to_string(ptr {arr_ptr})"
                ));
                self.ptrtoint(&ptr)
            }
        }
    }

    pub(in crate::emit) fn emit_to_string(&mut self, val: &str, kind: MirValueKind) -> String {
        match kind {
            MirValueKind::Unknown => self.emit_value_to_string(val, MirValueKind::Int),
            other => self.emit_value_to_string(val, other),
        }
    }

    pub(in crate::emit) fn emit_console_call(&mut self, args: &[mir::MirExprId], helper: &str) {
        if args.is_empty() {
            self.fn_ctx
                .push_inst(&format!("call void {helper}(ptr @.tsp_empty_str)"));
            return;
        }
        let mut acc = String::new();
        for (index, argument) in args.iter().enumerate() {
            let val = self.emit_expression(*argument);
            let kind = self.expression_value_kind(*argument);
            let rendered = self.emit_value_to_string(&val, kind);
            if index == 0 {
                acc = rendered;
            } else {
                let space_word = self.ptrtoint("@.tsp_space_str");
                let spaced = self.emit_string_concat(&acc, &space_word);
                acc = self.emit_string_concat(&spaced, &rendered);
            }
        }
        let acc_ptr = self.inttoptr(&acc);
        self.fn_ctx
            .push_inst(&format!("call void {helper}(ptr {acc_ptr})"));
    }

    pub(in crate::emit) fn emit_string_concat(&mut self, left: &str, right: &str) -> String {
        let left_ptr = self.inttoptr(left);
        let right_ptr = self.inttoptr(right);
        let res_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res_ptr} = call ptr @tsp_string_concat(ptr {left_ptr}, ptr {right_ptr})"
        ));
        self.ptrtoint(&res_ptr)
    }

    pub(in crate::emit) fn emit_array_set(&mut self, arr_word: &str, idx_val: &str, val: &str) {
        let arr_ptr = self.inttoptr(arr_word);
        self.fn_ctx.push_inst(&format!(
            "call void @tsp_array_set(ptr {arr_ptr}, i64 {idx_val}, i64 {val})"
        ));
    }

    pub(in crate::emit) fn emit_template_concat(
        &mut self,
        quasis: &[String],
        parts: &[mir::MirExprId],
    ) -> String {
        if quasis.len() != parts.len() + 1 {
            self.unsupported("模板字面量的结构");
            return "0".to_owned();
        }
        let mut acc = self.ptrtoint("@.tsp_empty_str");
        for (index, quasi) in quasis.iter().enumerate() {
            if !quasi.is_empty() {
                let sym = self.strings.intern(quasi);
                let quasi_word = self.ptrtoint(&sym);
                acc = self.emit_string_concat(&acc, &quasi_word);
            }
            if let Some(part) = parts.get(index) {
                let part_val = self.emit_expression(*part);
                let kind = self.expression_value_kind(*part);
                let rendered = match kind {
                    MirValueKind::Unknown => {
                        self.emit_value_to_string(&part_val, MirValueKind::Int)
                    }
                    other => self.emit_value_to_string(&part_val, other),
                };
                acc = self.emit_string_concat(&acc, &rendered);
            }
        }
        acc
    }

    pub(in crate::emit) fn expression_value_kind(&self, id: mir::MirExprId) -> MirValueKind {
        self.module
            .expression_value_kinds
            .get(id.index())
            .copied()
            .unwrap_or(MirValueKind::Unknown)
    }

    pub(in crate::emit) fn is_optional_string_code_point(&self, id: mir::MirExprId) -> bool {
        let (MirExpression::Call { callee, .. }
        | MirExpression::SpreadCall { callee, .. }
        | MirExpression::OptionalCall { callee, .. }) = self.module.expression(id)
        else {
            return false;
        };
        matches!(
            self.module.expression(*callee),
            MirExpression::Local { name }
                if matches!(
                    name.as_str(),
                    "$std:String_charCodeAt" | "$std:String_codePointAt"
                )
        )
    }

    pub(in crate::emit) fn emit_optional_undefined_compare(
        &mut self,
        value: &str,
        op: &str,
    ) -> String {
        let is_zero = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_zero} = icmp eq i64 {value}, 0"));
        let undefined = self.ptrtoint("@.tsp_undefined_str");
        let is_sentinel = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_sentinel} = icmp eq i64 {value}, {undefined}"));
        let matches_undefined = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{matches_undefined} = or i1 {is_zero}, {is_sentinel}"
        ));
        let equal = self.zext_i1_to_i64(&matches_undefined);
        if matches!(op, "==" | "===") {
            equal
        } else {
            let result = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{result} = xor i64 {equal}, 1"));
            result
        }
    }

    pub(in crate::emit) fn binary_add_is_string(
        &self,
        left: mir::MirExprId,
        right: mir::MirExprId,
    ) -> bool {
        self.expression_value_kind(left) == MirValueKind::String
            || self.expression_value_kind(right) == MirValueKind::String
    }

    pub(in crate::emit) fn load_var(&mut self, name: &str) -> String {
        if let Some(offset) = self.fn_ctx.gen_fields.get(name).copied() {
            let obj_word = self.load_var("$gen_self");
            let obj_ptr = self.inttoptr(&obj_word);
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            return self.load_i64(&slot_ptr);
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            return self.load_i64(&sym);
        }
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.load_i64(&cell)
        } else {
            self.load_i64(&ptr_name)
        }
    }

    pub(in crate::emit) fn load_var_or_fn(&mut self, name: &str) -> String {
        if self.fn_ctx.gen_fields.contains_key(name) {
            return self.load_var(name);
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            return self.load_i64(&sym);
        }
        if !self.fn_ctx.has_local(name) && self.declared_functions.contains(name) {
            let clos_sym = user_closure_symbol(name);
            return self.ptrtoint(&clos_sym);
        }
        self.load_var(name)
    }

    pub(in crate::emit) fn store_var(&mut self, name: &str, val: &str) {
        if let Some(offset) = self.fn_ctx.gen_fields.get(name).copied() {
            let obj_word = self.load_var("$gen_self");
            let obj_ptr = self.inttoptr(&obj_word);
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
            return;
        }
        if self.module.globals.contains(name) {
            let sym = user_global_symbol(name);
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {sym}"));
            return;
        }
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {cell}"));
        } else {
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {ptr_name}"));
        }
    }

    /// Loads the heap cell pointer (`ptrtoint` as `i64`) of a boxed local to
    /// place into a newly allocated closure's environment.
    pub(in crate::emit) fn load_var_cell_word(&mut self, name: &str) -> String {
        let (ptr_name, is_boxed) = self.fn_ctx.ensure_local(name);
        if is_boxed {
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = load ptr, ptr {ptr_name}"));
            self.ptrtoint(&cell)
        } else {
            // Defensive fallback: allocate a one-off cell with the current value.
            let val = self.load_i64(&ptr_name);
            let cell = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{cell} = call ptr @tsp_alloc(i64 8)"));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {cell}"));
            self.ptrtoint(&cell)
        }
    }

    pub(in crate::emit) fn load_i64(&mut self, ptr: &str) -> String {
        let reg = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{reg} = load i64, ptr {ptr}"));
        reg
    }

    pub(in crate::emit) fn load_ptr(&mut self, ptr: &str) -> String {
        let reg = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{reg} = load ptr, ptr {ptr}"));
        reg
    }

    pub(in crate::emit) fn is_nonzero(&mut self, val: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = icmp ne i64 {val}, 0"));
        cmp
    }

    pub(in crate::emit) fn zext_i1_to_i64(&mut self, cond: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = zext i1 {cond} to i64"));
        res
    }

    pub(in crate::emit) fn inttoptr(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = inttoptr i64 {val} to ptr"));
        res
    }

    pub(in crate::emit) fn ptrtoint(&mut self, ptr: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = ptrtoint ptr {ptr} to i64"));
        res
    }

    pub(in crate::emit) fn bitcast_i64_to_double(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = bitcast i64 {val} to double"));
        res
    }

    pub(in crate::emit) fn bitcast_double_to_i64(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = bitcast double {val} to i64"));
        res
    }

    pub(in crate::emit) fn sitofp_i64_to_double(&mut self, val: &str) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = sitofp i64 {val} to double"));
        res
    }
}
