//! Native codegen stdlib support helpers.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_std_i64(&mut self, func: &str, call_args: &[String]) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {func}({})",
            call_args.join(", ")
        ));
        res
    }

    pub(in crate::emit) fn emit_std_ptr(&mut self, func: &str, call_args: &[String]) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call ptr {func}({})",
            call_args.join(", ")
        ));
        self.ptrtoint(&res)
    }

    pub(in crate::emit) fn emit_std_void(&mut self, func: &str, call_args: &[String]) {
        self.fn_ctx
            .push_inst(&format!("call void {func}({})", call_args.join(", ")));
    }

    pub(in crate::emit) fn std_word(
        &mut self,
        args: &[mir::MirExprId],
        idx: usize,
        default: &str,
    ) -> String {
        match args.get(idx) {
            Some(id) => self.emit_expression(*id),
            None => default.to_owned(),
        }
    }

    pub(in crate::emit) fn std_kind_code(
        &self,
        args: &[mir::MirExprId],
        idx: usize,
    ) -> &'static str {
        match args.get(idx).map(|id| self.expression_value_kind(*id)) {
            Some(MirValueKind::String) => "2",
            Some(MirValueKind::Float) => "3",
            _ => "1",
        }
    }

    /// Writes back an in-place array result when the receiver is a local,
    /// guarding against a stale pointer after a reallocating callback.
    pub(in crate::emit) fn store_array_receiver(
        &mut self,
        receiver: mir::MirExprId,
        array_word: &str,
    ) -> String {
        if let mir::MirExpression::Local { name } = self.module.expression(receiver).clone() {
            self.store_var(&name, array_word);
        }
        array_word.to_owned()
    }

    pub(in crate::emit) fn std_to_double(&mut self, word: &str, kind: MirValueKind) -> String {
        if kind == MirValueKind::Float {
            self.bitcast_i64_to_double(word)
        } else {
            self.sitofp_i64_to_double(word)
        }
    }

    pub(in crate::emit) fn literal_int(&self, id: mir::MirExprId) -> Option<i64> {
        match self.module.expression(id) {
            mir::MirExpression::Literal(mir::MirLiteral::Int(value)) => Some(*value),
            _ => None,
        }
    }

    /// Reads the encoded iterable-shape words appended by MIR lowering.
    pub(in crate::emit) fn parse_shape(
        &self,
        args: &[mir::MirExprId],
        mut idx: usize,
    ) -> (Vec<i64>, usize) {
        let mut shape = Vec::new();
        if idx >= args.len() {
            return (vec![0], idx);
        }
        let code = self.literal_int(args[idx]).unwrap_or(6);
        shape.push(code);
        idx += 1;
        let extra = match code {
            1 => 2,
            5 => 5,
            _ => 0,
        };
        for _ in 0..extra {
            shape.push(
                args.get(idx)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0),
            );
            idx += 1;
        }
        (shape, idx)
    }

    /// Stores the given i64 words in a stack slot and returns the base pointer.
    pub(in crate::emit) fn emit_word_ptr(&mut self, values: &[String]) -> String {
        let count = values.len().max(1);
        let arr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr} = alloca [{count} x i64]"));
        for (index, value) in values.iter().enumerate() {
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds [{count} x i64], ptr {arr}, i64 0, i64 {index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {value}, ptr {slot}"));
        }
        arr
    }

    pub(in crate::emit) fn emit_collection_iterator(
        &mut self,
        class_name: &str,
        source_ptr: &str,
        mode: i64,
    ) -> String {
        let (class_id, vtable) = {
            let class = self
                .module
                .classes
                .iter()
                .find(|class| class.name == class_name)
                .unwrap_or_else(|| panic!("missing collection iterator class {class_name}"));
            (class.class_id, user_vtable_symbol(&class.name))
        };
        self.emit_std_i64(
            "@tsp_collection_iterator_init",
            &[
                format!("ptr {source_ptr}"),
                format!("i64 {class_id}"),
                format!("ptr {vtable}"),
                format!("i64 {mode}"),
            ],
        )
    }

    /// Consumes a cursor through `next()` (at `next_slot`) into a fresh array.
    pub(in crate::emit) fn emit_iterator_to_array(
        &mut self,
        iterator_word: &str,
        next_slot: i64,
    ) -> String {
        let array_slot = self.fn_ctx.alloc_slot();
        let initial = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{initial} = call ptr @tsp_array_empty()"));
        self.fn_ctx
            .push_inst(&format!("store ptr {initial}, ptr {array_slot}"));
        let loop_label = self.fn_ctx.fresh_label("itarr_loop");
        let body_label = self.fn_ctx.fresh_label("itarr_body");
        let done_label = self.fn_ctx.fresh_label("itarr_done");
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&loop_label);
        let res_word =
            self.emit_virtual_call_with_word(iterator_word, next_slot.max(0) as usize, &[]);
        let res_ptr = self.inttoptr(&res_word);
        let tag_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{tag_ptr} = getelementptr inbounds i64, ptr {res_ptr}, i64 0"
        ));
        let tag = self.load_i64(&tag_ptr);
        let is_yield = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{is_yield} = icmp eq i64 {tag}, 0"));
        self.fn_ctx
            .emit_cond_br(&is_yield, &body_label, &done_label);
        self.fn_ctx.emit_label(&body_label);
        let value_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{value_ptr} = getelementptr inbounds i64, ptr {res_ptr}, i64 1"
        ));
        let value = self.load_i64(&value_ptr);
        let current = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{current} = load ptr, ptr {array_slot}"));
        let next_array = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{next_array} = call ptr @tsp_array_push(ptr {current}, i64 {value})"
        ));
        self.fn_ctx
            .push_inst(&format!("store ptr {next_array}, ptr {array_slot}"));
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&done_label);
        let array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{array} = load ptr, ptr {array_slot}"));
        array
    }
}
