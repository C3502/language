//! Native codegen: member, index, array, enum, object and closure lowering.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_match(
        &mut self,
        subject: mir::MirExprId,
        subject_name: &str,
        arms: &[mir::MirMatchArm],
    ) -> String {
        let result_slot = self.fn_ctx.alloc_slot();
        let subject_val = self.emit_expression(subject);
        self.store_var(subject_name, &subject_val);

        let end = self.fn_ctx.fresh_label("match_end");
        self.match_contexts.push(MatchContext {
            result_slot: result_slot.clone(),
            end_label: end.clone(),
        });
        for arm in arms {
            let next_arm = self.fn_ctx.fresh_label("match_next");
            if let Some(test) = arm.test {
                let test_val = self.emit_expression(test);
                let test_i1 = self.is_nonzero(&test_val);
                let passed = self.fn_ctx.fresh_label("match_test_ok");
                self.fn_ctx.emit_cond_br(&test_i1, &passed, &next_arm);
                self.fn_ctx.emit_label(&passed);
            }
            for (name, val_expr) in &arm.bindings {
                let val = self.emit_expression(*val_expr);
                self.store_var(name, &val);
            }
            if let Some(guard) = arm.guard {
                let guard_val = self.emit_expression(guard);
                let guard_i1 = self.is_nonzero(&guard_val);
                let guard_ok = self.fn_ctx.fresh_label("match_guard_ok");
                self.fn_ctx.emit_cond_br(&guard_i1, &guard_ok, &next_arm);
                self.fn_ctx.emit_label(&guard_ok);
            }
            match &arm.body {
                MirMatchBody::Expr(expr) => {
                    let body_val = self.emit_expression(*expr);
                    self.fn_ctx
                        .push_inst(&format!("store i64 {body_val}, ptr {result_slot}"));
                    self.fn_ctx.emit_br(&end);
                }
                MirMatchBody::Block(stmts) => {
                    self.emit_statements(stmts);
                    if !self.fn_ctx.terminated {
                        self.fn_ctx
                            .push_inst(&format!("store i64 0, ptr {result_slot}"));
                        self.fn_ctx.emit_br(&end);
                    }
                }
            }
            self.fn_ctx.emit_label(&next_arm);
        }
        self.match_contexts.pop();
        self.fn_ctx
            .push_inst(&format!("store i64 0, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }

    pub(in crate::emit) fn emit_member(
        &mut self,
        property: &str,
        object: mir::MirExprId,
        obj_val: &str,
    ) -> String {
        if property == "length" {
            let helper = match self.expression_value_kind(object) {
                MirValueKind::String => "@tsp_strlen",
                MirValueKind::Array
                | MirValueKind::Unknown
                | MirValueKind::Null
                | MirValueKind::Undefined => "@tsp_array_length",
                _ => {
                    self.unsupported(format!("成员 `{property}` 的目标类型"));
                    return "0".to_owned();
                }
            };
            let obj_ptr = self.inttoptr(obj_val);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{res} = call i64 {helper}(ptr {obj_ptr})"));
            return res;
        }
        if property == "signal" {
            let obj_ptr = self.inttoptr(obj_val);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_controller_signal(i64 {obj_val})"
            ));
            let _ = obj_ptr;
            return res;
        }
        if property == "aborted" {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_signal_aborted(i64 {obj_val})"
            ));
            return res;
        }
        if property == "active" {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_timer_active(i64 {obj_val})"
            ));
            return res;
        }
        if property == "reason" {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_abort_signal_reason(i64 {obj_val})"
            ));
            return res;
        }
        if property == "message" {
            let obj_ptr = self.inttoptr(obj_val);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_error_message(i64 {obj_val})"
            ));
            let _ = obj_ptr;
            return res;
        }
        if matches!(property, "promise" | "resolve" | "reject") {
            let obj_ptr = self.inttoptr(obj_val);
            let offset = match property {
                "promise" => 0,
                "resolve" => 1,
                _ => 2,
            };
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            return self.load_i64(&slot);
        }
        self.unsupported(format!("成员 `{property}`（目前不支持该成员访问）"));
        "0".to_owned()
    }

    pub(in crate::emit) fn emit_index(
        &mut self,
        object: mir::MirExprId,
        obj_val: &str,
        idx_val: &str,
    ) -> String {
        let obj_ptr = self.inttoptr(obj_val);
        if self.expression_value_kind(object) == MirValueKind::String {
            let res_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res_ptr} = call ptr @tsp_string_index(ptr {obj_ptr}, i64 {idx_val})"
            ));
            self.ptrtoint(&res_ptr)
        } else {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 @tsp_array_index(ptr {obj_ptr}, i64 {idx_val})"
            ));
            res
        }
    }

    pub(in crate::emit) fn emit_array_literal(&mut self, elements: &[mir::MirExprId]) -> String {
        let count = elements.len();
        let arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_array_new(i64 {count})"));
        for (index, element) in elements.iter().enumerate() {
            let elem_val = self.emit_expression(*element);
            let slot_ptr = self.fn_ctx.fresh_reg();
            let elem_index = index + 1;
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {arr_ptr}, i64 {elem_index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {elem_val}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&arr_ptr)
    }

    pub(in crate::emit) fn emit_word_array(&mut self, values: &[String]) -> String {
        let count = values.len();
        let bytes = 8 + count * 8;
        let arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {count}, ptr {arr_ptr}"));
        for (index, value) in values.iter().enumerate() {
            let slot_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {arr_ptr}, i64 {}",
                index + 1
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {value}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&arr_ptr)
    }

    pub(in crate::emit) fn emit_array_concat(&mut self, segments: &[MirArraySegment]) -> String {
        let mut arr_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{arr_ptr} = call ptr @tsp_array_empty()"));
        for seg in segments {
            match seg {
                MirArraySegment::Value(expr) => {
                    let val = self.emit_expression(*expr);
                    let next_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{next_ptr} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {val})"
                    ));
                    arr_ptr = next_ptr;
                }
                MirArraySegment::Spread(expr) => {
                    let src_word = self.emit_expression(*expr);
                    let src_ptr = self.inttoptr(&src_word);
                    let next_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{next_ptr} = call ptr @tsp_array_append_all(ptr {arr_ptr}, ptr {src_ptr})"
                    ));
                    arr_ptr = next_ptr;
                }
            }
        }
        self.ptrtoint(&arr_ptr)
    }

    pub(in crate::emit) fn emit_tagged_enum_words(
        &mut self,
        tag: i64,
        values: &[String],
    ) -> String {
        let bytes = 8 + values.len() * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx
            .push_inst(&format!("store i64 {tag}, ptr {obj_ptr}"));
        for (index, val) in values.iter().enumerate() {
            let slot_ptr = self.fn_ctx.fresh_reg();
            let offset = index + 1;
            self.fn_ctx.push_inst(&format!(
                "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
        }
        self.ptrtoint(&obj_ptr)
    }

    pub(in crate::emit) fn emit_tagged_enum(
        &mut self,
        tag: i64,
        fields: &[mir::MirExprId],
    ) -> String {
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            values.push(self.emit_expression(*field));
        }
        self.emit_tagged_enum_words(tag, &values)
    }

    pub(in crate::emit) fn emit_new_object(
        &mut self,
        class_id: i64,
        class_name: &str,
        field_count: usize,
        ctor_fn: &str,
        args: &[MirCallArg],
        type_descs: &[mir::MirExprId],
    ) -> String {
        let bytes = (2 + field_count) * 8;
        let obj_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{obj_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        self.fn_ctx.push_inst(&format!(
            "call void @llvm.memset.p0.i64(ptr {obj_ptr}, i8 0, i64 {bytes}, i1 false)"
        ));
        self.fn_ctx
            .push_inst(&format!("store i64 {class_id}, ptr {obj_ptr}"));
        let vt_slot = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{vt_slot} = getelementptr inbounds i64, ptr {obj_ptr}, i64 1"
        ));
        let vt_sym = user_vtable_symbol(class_name);
        self.fn_ctx
            .push_inst(&format!("store ptr {vt_sym}, ptr {vt_slot}"));
        let obj_word = self.ptrtoint(&obj_ptr);
        if !type_descs.is_empty() {
            let (count, argv) = self.emit_desc_args_ptr(type_descs);
            let desc = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{desc} = call ptr @tsp_make_class_desc(i64 {class_id}, i64 {count}, ptr {argv})"
            ));
            self.fn_ctx.push_inst(&format!(
                "call void @tsp_set_type_desc(i64 {obj_word}, ptr {desc})"
            ));
        }
        let thunk_sym = user_thunk_symbol(ctor_fn);
        let _ = self.emit_thunk_call_with_receiver(&thunk_sym, &obj_word, args);
        obj_word
    }

    pub(in crate::emit) fn emit_virtual_call(
        &mut self,
        object: mir::MirExprId,
        vtable_slot: usize,
        args: &[MirCallArg],
    ) -> String {
        let obj_word = self.emit_expression(object);
        self.emit_virtual_call_with_word(&obj_word, vtable_slot, args)
    }

    pub(in crate::emit) fn emit_virtual_call_with_word(
        &mut self,
        obj_word: &str,
        vtable_slot: usize,
        args: &[MirCallArg],
    ) -> String {
        let obj_ptr = self.inttoptr(obj_word);
        const ITERATOR_HELPER_SLOTS: &[usize] = &[3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
        if ITERATOR_HELPER_SLOTS.contains(&vtable_slot) {
            let argv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!("{argv} = alloca [5 x i64]"));
            let mut argc = 1usize;
            let first = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{first} = getelementptr inbounds [5 x i64], ptr {argv}, i64 0, i64 0"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {obj_word}, ptr {first}"));
            for arg in args {
                let MirCallArg::Value(expr) = arg else {
                    self.unsupported("Iterator.Object 助手的可变参数展开");
                    continue;
                };
                let value = self.emit_expression(*expr);
                let slot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot} = getelementptr inbounds [5 x i64], ptr {argv}, i64 0, i64 {argc}"
                ));
                self.fn_ctx
                    .push_inst(&format!("store i64 {value}, ptr {slot}"));
                argc += 1;
            }
            if vtable_slot == 9 {
                // `reduce(callback[, initial])` is registered with four
                // parameters: `(this, callback, initial, has_init)`.
                let has_init = argc >= 3;
                if argc < 3 {
                    let slot = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{slot} = getelementptr inbounds [5 x i64], ptr {argv}, i64 0, i64 2"
                    ));
                    self.fn_ctx.push_inst(&format!("store i64 0, ptr {slot}"));
                }
                let has_slot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{has_slot} = getelementptr inbounds [5 x i64], ptr {argv}, i64 0, i64 3"
                ));
                let has_value = if has_init { 1 } else { 0 };
                self.fn_ctx
                    .push_inst(&format!("store i64 {has_value}, ptr {has_slot}"));
                argc = 4;
            }
            let base = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{base} = getelementptr inbounds [5 x i64], ptr {argv}, i64 0, i64 0"
            ));
            let thunk = self.emit_lenient_vtable_thunk(&obj_ptr, vtable_slot);
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk}(ptr null, i64 {argc}, ptr {base})"
            ));
            return res;
        }
        let vt_field = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{vt_field} = getelementptr inbounds i64, ptr {obj_ptr}, i64 1"
        ));
        let vt_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{vt_ptr} = load ptr, ptr {vt_field}"));
        let fn_slot = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{fn_slot} = getelementptr inbounds ptr, ptr {vt_ptr}, i64 {vtable_slot}"
        ));
        let thunk_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{thunk_ptr} = load ptr, ptr {fn_slot}"));
        self.emit_thunk_call_with_receiver(&thunk_ptr, obj_word, args)
    }

    /// Loads a vtable entry, tolerating classes whose vtable is shorter than
    /// `slot` (used for default `Iterator.Object` helpers).
    pub(in crate::emit) fn emit_lenient_vtable_thunk(
        &mut self,
        obj_ptr: &str,
        vtable_slot: usize,
    ) -> String {
        let vt_field = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{vt_field} = getelementptr inbounds i64, ptr {obj_ptr}, i64 1"
        ));
        let vt_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{vt_ptr} = load ptr, ptr {vt_field}"));
        let fn_slot = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{fn_slot} = getelementptr inbounds ptr, ptr {vt_ptr}, i64 {vtable_slot}"
        ));
        let thunk_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{thunk_ptr} = load ptr, ptr {fn_slot}"));
        thunk_ptr
    }

    pub(in crate::emit) fn emit_iterable_to_array(
        &mut self,
        object: mir::MirExprId,
        plan: mir::MirIterablePlan,
    ) -> String {
        let object_word = self.emit_expression(object);
        let iterator_word = match plan.iterator_slot {
            Some(iterator_slot) => {
                self.emit_virtual_call_with_word(&object_word, iterator_slot, &[])
            }
            None => object_word,
        };

        let array_slot = self.fn_ctx.alloc_slot();
        let initial_array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{initial_array} = call ptr @tsp_array_empty()"));
        self.fn_ctx
            .push_inst(&format!("store ptr {initial_array}, ptr {array_slot}"));

        let loop_label = self.fn_ctx.fresh_label("iterable_loop");
        let body_label = self.fn_ctx.fresh_label("iterable_body");
        let done_label = self.fn_ctx.fresh_label("iterable_done");
        self.fn_ctx.emit_br(&loop_label);
        self.fn_ctx.emit_label(&loop_label);

        let next_word = self.emit_virtual_call_with_word(&iterator_word, plan.next_slot, &[]);
        let result_ptr = self.inttoptr(&next_word);
        let tag_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{tag_ptr} = getelementptr inbounds i64, ptr {result_ptr}, i64 0"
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
            "{value_ptr} = getelementptr inbounds i64, ptr {result_ptr}, i64 1"
        ));
        let value = self.load_i64(&value_ptr);
        let current_array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{current_array} = load ptr, ptr {array_slot}"));
        let next_array = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{next_array} = call ptr @tsp_array_push(ptr {current_array}, i64 {value})"
        ));
        self.fn_ctx
            .push_inst(&format!("store ptr {next_array}, ptr {array_slot}"));
        self.fn_ctx.emit_br(&loop_label);

        self.fn_ctx.emit_label(&done_label);
        let array = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{array} = load ptr, ptr {array_slot}"));
        self.ptrtoint(&array)
    }

    pub(in crate::emit) fn emit_thunk_call_with_receiver(
        &mut self,
        thunk_operand: &str,
        receiver_word: &str,
        args: &[MirCallArg],
    ) -> String {
        let has_spread = args.iter().any(|a| matches!(a, MirCallArg::Spread(_)));
        if has_spread {
            let mut arr_ptr = self.fn_ctx.fresh_reg();
            self.fn_ctx
                .push_inst(&format!("{arr_ptr} = call ptr @tsp_array_empty()"));
            let pushed_recv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{pushed_recv} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {receiver_word})"
            ));
            arr_ptr = pushed_recv;
            for arg in args {
                match arg {
                    MirCallArg::Value(e) => {
                        let v = self.emit_expression(*e);
                        let next = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{next} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {v})"
                        ));
                        arr_ptr = next;
                    }
                    MirCallArg::Spread(e) => {
                        let src_word = self.emit_expression(*e);
                        let src_ptr = self.inttoptr(&src_word);
                        let next = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{next} = call ptr @tsp_array_append_all(ptr {arr_ptr}, ptr {src_ptr})"
                        ));
                        arr_ptr = next;
                    }
                }
            }
            let argc = self.load_i64(&arr_ptr);
            let argv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
            ));
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_operand}(ptr null, i64 {argc}, ptr {argv})"
            ));
            return res;
        }

        let mut vals = Vec::with_capacity(1 + args.len());
        vals.push(receiver_word.to_owned());
        for arg in args {
            let MirCallArg::Value(e) = arg else {
                unreachable!()
            };
            vals.push(self.emit_expression(*e));
        }
        self.fn_ctx.max_indirect_argc = self.fn_ctx.max_indirect_argc.max(vals.len());
        for (index, val) in vals.iter().enumerate() {
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr %call_argv, i64 {index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot}"));
        }
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {thunk_operand}(ptr null, i64 {}, ptr %call_argv)",
            vals.len()
        ));
        res
    }

    pub(in crate::emit) fn emit_make_closure(
        &mut self,
        function: &str,
        captures: &[String],
    ) -> String {
        if captures.is_empty() {
            let clos_sym = user_closure_symbol(function);
            return self.ptrtoint(&clos_sym);
        }
        let bytes = 16 + captures.len() * 8;
        let clos_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{clos_ptr} = call ptr @tsp_alloc(i64 {bytes})"));
        let thunk_sym = user_thunk_symbol(function);
        self.fn_ctx
            .push_inst(&format!("store ptr {thunk_sym}, ptr {clos_ptr}"));
        let count_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{count_ptr} = getelementptr inbounds i64, ptr {clos_ptr}, i64 1"
        ));
        self.fn_ctx
            .push_inst(&format!("store i64 {}, ptr {count_ptr}", captures.len()));
        for (index, cap_name) in captures.iter().enumerate() {
            let cell_word = self.load_var_cell_word(cap_name);
            let cap_slot = self.fn_ctx.fresh_reg();
            let offset = 2 + index;
            self.fn_ctx.push_inst(&format!(
                "{cap_slot} = getelementptr inbounds i64, ptr {clos_ptr}, i64 {offset}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {cell_word}, ptr {cap_slot}"));
        }
        self.ptrtoint(&clos_ptr)
    }
}
